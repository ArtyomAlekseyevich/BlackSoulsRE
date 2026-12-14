# Extra tile layers: tiles from any tileset on any map.
#
# A map may come with `Data/MapNNN.layers` (normally from a mod; the format
# is documented in the engine's `rgx_formats::layers`). Each layer names a
# tileset and holds three tile layers like the map's own. They are drawn by
# one more Tilemap each, in the map's viewport above its own tilemap, and the
# standard Game_Map tile queries (passage, ladder, bush, counter, damage
# floor, terrain tag) look at them first, each with its own tileset's flags.
#
# Nothing is stored in Game_Map or any other saved object, so saves stay
# loadable without the engine. Maps without a layers file only pay for one
# lookup per query.

module RGX
  module Layers
    MAGIC = "RGXLAYER".b
    VERSION = 1

    # One extra layer as loaded: tileset id, name, and a w x h x 4 Table
    # (z 3 stays empty: no shadows or regions on extra layers).
    Layer = Struct.new(:tileset_id, :name, :table, :flags)

    @map_id = nil
    @layers = nil

    class << self
      # Parses a layers file. Returns [width, height, [[tileset_id, name,
      # packed tiles], ...]] or raises ArgumentError.
      def parse(bytes)
        b = bytes.b
        raise ArgumentError, "not a layers file" unless b.byteslice(0, 8) == MAGIC
        raise ArgumentError, "file is cut short" if b.bytesize < 24
        version, w, h, count = b.unpack("L<4", offset: 8)
        raise ArgumentError, "unsupported layers file version #{version}" unless version == VERSION
        raise ArgumentError, "bad map size #{w}x#{h}" if w <= 0 || h <= 0 || w > 10_000 || h > 10_000
        raise ArgumentError, "too many layers (#{count})" if count > 256
        pos = 24
        cells = w * h * 3
        list = Array.new(count) do |i|
          raise ArgumentError, "layer #{i}: cut short" if pos + 8 > b.bytesize
          tileset_id, len = b.unpack("L<2", offset: pos)
          pos += 8
          raise ArgumentError, "layer #{i}: cut short" if len > 4096 || pos + len + cells * 2 > b.bytesize
          name = b.byteslice(pos, len).force_encoding("UTF-8")
          pos += len
          tiles = b.byteslice(pos, cells * 2)
          pos += cells * 2
          [tileset_id, name, tiles]
        end
        raise ArgumentError, "unexpected bytes after the last layer" unless pos == b.bytesize
        [w, h, list]
      end

      # The extra layers of a map, loaded once per map; nil when it has none.
      def for_map(map_id)
        map_id = map_id.to_i
        return @layers if map_id == @map_id
        @map_id = map_id
        @layers = load(map_id)
      end

      def load(map_id)
        path = format("Data/Map%03d.layers", map_id)
        data = RGX.read_file(path) or return nil
        w, h, list = parse(data)
        mw, mh = $game_map ? [$game_map.width, $game_map.height] : [w, h]
        RGX.log("#{path}: made for a #{w}x#{h} map, map is #{mw}x#{mh}; fitted") if [w, h] != [mw, mh]
        tilesets = $data_tilesets || []
        layers = list.filter_map do |tileset_id, name, tiles|
          tileset = tilesets[tileset_id]
          unless tileset
            RGX.log("#{path}: layer #{name.inspect} uses missing tileset #{tileset_id}; skipped")
            next
          end
          values = tiles.unpack("s<*")
          table = Table.new(mw, mh, 4)
          data = table.instance_variable_get(:@data)
          3.times do |z|
            [h, mh].min.times do |y|
              src = w * (y + h * z)
              dst = mw * (y + mh * z)
              n = [w, mw].min
              data[dst, n] = values[src, n]
            end
          end
          Layer.new(tileset_id, name, table, tileset.flags)
        end
        RGX.log("#{path}: #{layers.size} extra layer(s)")
        layers.empty? ? nil : layers
      rescue ArgumentError => e
        RGX.log("#{path}: #{e.message}; ignored")
        nil
      end

      # [tile_id, flags] pairs at (x, y) on the extra layers, topmost first.
      def tiles_at(layers, x, y)
        out = []
        layers.reverse_each do |l|
          2.downto(0) do |z|
            id = l.table[x, y, z]
            out << [id, l.flags] if id && id != 0
          end
        end
        out
      end

      def install_hooks
        return if @installed
        install_map_hooks
        install_spriteset_hooks
        @installed = true
      end

      def install_map_hooks
        return unless defined?(Game_Map) && Game_Map.method_defined?(:check_passage)
        Game_Map.prepend(Module.new do
          def setup(map_id, *rest)
            super
            RGX::Layers.for_map(map_id)
          end

          # Every tile at (x, y) with the flags it is looked up in: event
          # tiles, then extra layers (topmost first), then the map's own.
          def rgx_flagged_tiles(x, y, layers, events)
            own = tileset.flags
            list = events ? tile_events_xy(x, y).map { |ev| [ev.tile_id, own] } : []
            list.concat(RGX::Layers.tiles_at(layers, x, y))
            layered_tiles(x, y).each { |id| list << [id, own] }
            list
          end

          def check_passage(x, y, bit)
            layers = RGX::Layers.for_map(@map_id)
            return super unless layers
            rgx_flagged_tiles(x, y, layers, true).each do |id, flags|
              flag = flags[id]
              next if flag & 0x10 != 0
              return true if flag & bit == 0
              return false if flag & bit == bit
            end
            false
          end

          def layered_tiles_flag?(x, y, bit)
            layers = RGX::Layers.for_map(@map_id)
            return super unless layers
            rgx_flagged_tiles(x, y, layers, false).any? { |id, flags| flags[id] & bit != 0 }
          end

          def terrain_tag(x, y)
            layers = RGX::Layers.for_map(@map_id)
            return super unless layers
            return 0 unless valid?(x, y)
            rgx_flagged_tiles(x, y, layers, false).each do |id, flags|
              tag = flags[id] >> 12
              return tag if tag > 0
            end
            0
          end
        end)
      end

      def install_spriteset_hooks
        return unless defined?(Spriteset_Map) && Spriteset_Map.method_defined?(:update_tilemap)
        Spriteset_Map.prepend(Module.new do
          def create_tilemap
            super
            rgx_create_layers
          end

          def update_tilemap
            super
            rgx_update_layers
          end

          def dispose_tilemap
            rgx_dispose_layers
            super
          end

          def rgx_create_layers
            @rgx_layers_map = $game_map.map_id
            layers = RGX::Layers.for_map(@rgx_layers_map)
            @rgx_tilemaps = (layers || []).map do |l|
              tm = Tilemap.new(@tilemap.viewport)
              tileset = $data_tilesets[l.tileset_id]
              tileset.tileset_names.each_with_index { |name, i| tm.bitmaps[i] = Cache.tileset(name) }
              tm.flags = l.flags
              tm.map_data = l.table
              tm
            end
          end

          def rgx_update_layers
            # The spriteset outlives a transfer; follow the map it now shows.
            if @rgx_layers_map != $game_map.map_id
              rgx_dispose_layers
              rgx_create_layers
            end
            return if @rgx_tilemaps.nil? || @rgx_tilemaps.empty?
            @rgx_tilemaps.each do |tm|
              tm.ox = @tilemap.ox
              tm.oy = @tilemap.oy
              tm.visible = @tilemap.visible
              tm.update
            end
          end

          def rgx_dispose_layers
            (@rgx_tilemaps || []).each { |tm| tm.dispose unless tm.disposed? }
            @rgx_tilemaps = []
          end
        end)
      end
    end
  end

  class << self
    prepend(Module.new do
      def install_hooks
        super
      ensure
        RGX::Layers.install_hooks
      end
    end)
  end
end
