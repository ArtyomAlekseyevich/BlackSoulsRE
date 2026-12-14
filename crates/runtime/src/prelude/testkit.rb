# In-game testing kit for modders: press F3 on the map.
#
# A menu over the paused map (built from the game's own Window_Command and
# Window_Selectable, so it looks and behaves like the game's menus) to:
#
# - teleport to any map: a list of every map (tree order, translated names
#   with the id), filtered by typing letters and digits; the player lands
#   where the game's own Transfer Player commands into that map land, or
#   on the passable tile nearest the map's centre
# - go back to where the last teleport started, and keep bookmarks
#   (`rgx-testkit-bookmarks.txt` in the save folder)
# - walk through walls, move faster, lighting / fog / the game's overlay
#   planes / pictures on and off, reset the screen tint
# - heal the party, add gold, flip switches and set variables by id
# - a corner readout of map id, position, region, terrain tag and the tile
#   ids under the player
#
# Nothing here changes the game until it is used: the toggles live in this
# module (never in a save), and only the actions the player picks (teleport,
# heal, gold, switches, variables, tint) touch game state.
#
# Keys inside the kit: arrows / Enter / Esc as in the game's menus, F3 closes
# it. Lists that take typing (map search, switch and variable ids) read the
# letter and digit keys raw (`RGX.pressed("key:KeyA")`), and ignore the game
# buttons those keys are also bound to while they are held.
#
# Scripts and tests can drive it directly: RGX::TestKit.open!, .teleport(id),
# .search = "house", .landing(id), .toggle(:noclip), .menu_symbols.

module RGX
  module TestKit
    HOTKEY = "F3"
    BOOKMARKS = "rgx-testkit-bookmarks.txt"
    LETTERS = ("A".."Z").map { |c| "Key#{c}" }.freeze
    DIGITS = (0..9).map { |d| "Digit#{d}" }.freeze
    # Raw keys that type; while one is held the game buttons they double as
    # (X = cancel, Z = confirm, WASD = walk) are ignored by the kit's lists.
    TYPING = (LETTERS + DIGITS + %w[Minus Backspace Delete]).freeze
    MENU_WIDTH = 250
    Z = 400
    # How long typed digits keep adding to the id being jumped to.
    JUMP_FRAMES = 60
    # Switch and variable lists show this many ids a page (L / R turn
    # pages), so thousands of them do not need one bitmap as tall as all.
    DATA_PAGE = 100
    HUD_LINE = 18

    @held = Hash.new(0)
    @open = false
    @noclip = false
    @speed = 0
    @hud = false
    @hide_planes = nil
    @hide_pictures = nil
    @prev = nil
    @search = ""

    class << self
      attr_reader :noclip, :speed, :hud, :hide_planes, :hide_pictures, :prev, :search
      attr_accessor :installed

      def open?; @open; end

      # ---- raw keys ---------------------------------------------------------

      def poll(names)
        names.each { |n| @held[n] = RGX.pressed("key:#{n}") ? @held[n] + 1 : 0 }
      end

      def key_trigger?(name); @held[name] == 1; end

      def key_repeat?(name)
        n = @held[name]
        n == 1 || (n >= 24 && (n - 24) % 6 == 0)
      end

      def typing?
        TYPING.any? { |n| @held[n] > 0 }
      end

      # Lists that take only digits (switch and variable ids) keep the
      # letter keys for the game's buttons, so L / R still turn pages.
      def typing_digits?
        (DIGITS + %w[Minus Backspace Delete]).any? { |n| @held[n] > 0 }
      end

      # The characters typed this frame (with key repeat).
      def typed(digits_only = false)
        keys = digits_only ? DIGITS + %w[Minus] : LETTERS + DIGITS + %w[Minus]
        keys.select { |k| key_repeat?(k) }.map do |k|
          case k
          when /\AKey(.)\z/ then $1.downcase
          when /\ADigit(\d)\z/ then $1
          else "-"
          end
        end.join
      end

      # ---- names ------------------------------------------------------------

      # Every translation table entry, editor names (maps, switches,
      # variables) included; the in-game table leaves those out.
      def names
        @names ||= begin
          table = {}
          RGX.list("translations/").sort.each do |path|
            next unless path.downcase.end_with?(".tsv")
            data = RGX.read_file(path) or next
            RGX::Translation.parse(data.force_encoding("UTF-8").scrub).each do |source, target, _|
              table[source] = target unless target.empty?
            end
          end
          table
        end
      end

      def tr(text)
        text = text.to_s
        names[text] || names[text.strip] || RGX::Translation.apply(text)
      end

      def map_name(id)
        info = $data_mapinfos && $data_mapinfos[id]
        info ? tr(info.name) : "?"
      end

      # [[id, depth, name, search text]] in the editor's tree order.
      def map_tree
        @map_tree ||= begin
          infos = $data_mapinfos || {}
          depth = lambda do |id|
            d = 0
            seen = {}
            while (p = infos[id]&.parent_id).to_i > 0 && !seen[id]
              seen[id] = true
              d += 1
              id = p
            end
            d
          end
          infos.sort_by { |id, info| [info.order.to_i, id] }.map do |id, info|
            name = tr(info.name)
            [id, depth.call(id), name, format("%03d %d %s %s", id, id, name, info.name).downcase]
          end
        end
      end

      def maps
        q = @search.strip.downcase
        return map_tree if q.empty?
        hits = map_tree.select { |_, _, _, text| q.split.all? { |w| text.include?(w) } }
        exact = hits.select { |id, *| id.to_s == q || format("%03d", id) == q }
        (exact + (hits - exact)).map { |id, _, name, text| [id, 0, name, text] }
      end

      def search=(text)
        @search = text.to_s
        if @sub.is_a?(MapListWindow) && !@sub.disposed?
          @sub.refresh
          @sub.select(0)
        end
        show_hint
      end

      # ---- landing spots ----------------------------------------------------

      def load_map(id)
        load_data(format("Data/Map%03d.rvdata2", id))
      rescue StandardError
        nil
      end

      # Destinations of the game's own Transfer Player commands, per map:
      # {map_id => {[x, y] => [count, direction]}}. Built once, on first use.
      def transfers
        @transfers ||= begin
          found = Hash.new { |h, k| h[k] = {} }
          note = lambda do |list|
            (list || []).each do |c|
              next unless c.code == 201 && c.parameters[0] == 0
              _, map_id, x, y, d = c.parameters
              spot = (found[map_id][[x, y]] ||= [0, d])
              spot[0] += 1
            end
          end
          ($data_mapinfos || {}).each_key do |id|
            map = load_map(id) or next
            map.events.each_value { |ev| ev.pages.each { |pg| note.call(pg.list) } }
          end
          ($data_common_events || []).compact.each { |ce| note.call(ce.list) }
          found
        end
      end

      # Whether the tile itself lets the player stand there, by the same
      # rule as the game's passage check (top layer first, star tiles skipped).
      def tile_passable?(map, flags, x, y)
        [2, 1, 0].each do |z|
          flag = flags[map.data[x, y, z]]
          next if flag & 0x10 != 0
          return true if flag & 0x0f == 0
          return false if flag & 0x0f == 0x0f
        end
        false
      end

      def standable?(map, flags, x, y)
        return false unless x >= 0 && y >= 0 && x < map.width && y < map.height
        return false unless tile_passable?(map, flags, x, y)
        map.events.each_value.none? do |ev|
          ev.x == x && ev.y == y && ev.pages.any? { |pg| pg.priority_type == 1 && !pg.through }
        end
      end

      # [x, y, direction] for arriving on map `id`, or nil when it has no data:
      # the most used Transfer Player destination into it that stands on a
      # passable tile, else the passable tile nearest its centre.
      def landing(id)
        map = load_map(id) or return nil
        spots = transfers.fetch(id, {}).sort_by { |(x, y), (n, _)| [-n, y, x] }
        inside = spots.select { |(x, y), _| x >= 0 && y >= 0 && x < map.width && y < map.height }
        flags = $data_tilesets[map.tileset_id].flags
        # Cutscenes also move the player onto water or walls; prefer a spot
        # the player can walk away from.
        spot = inside.find { |(x, y), _| tile_passable?(map, flags, x, y) } || inside[0]
        return [spot[0][0], spot[0][1], spot[1][1].to_i.nonzero? || 2] if spot
        cx = map.width / 2
        cy = map.height / 2
        best = nil
        (0..[map.width, map.height].max).each do |r|
          ring = []
          (-r..r).each do |dx|
            (-r..r).each do |dy|
              next unless [dx.abs, dy.abs].max == r
              ring << [cx + dx, cy + dy] if standable?(map, flags, cx + dx, cy + dy)
            end
          end
          best = ring.min_by { |x, y| [(x - cx)**2 + (y - cy)**2, y, x] }
          break if best
        end
        best ||= [cx, cy]
        [best[0], best[1], 2]
      end

      # ---- actions ----------------------------------------------------------

      # Sends the player to map `id`, at (x, y) or its landing spot.
      def teleport(id, x = nil, y = nil, d = nil)
        id = id.to_i
        unless x && y
          spot = landing(id) or return nil
          x, y, d = spot
        end
        @prev = here
        $game_temp.fade_type = 0 if $game_temp.respond_to?(:fade_type=)
        $game_player.reserve_transfer(id, x, y, d || $game_player.direction)
        close
        [id, x, y]
      end

      def here
        [$game_map.map_id, $game_player.x, $game_player.y, $game_player.direction]
      end

      def go_back
        return nil unless @prev
        teleport(*@prev)
      end

      def toggle(what)
        case what
        when :noclip then @noclip = !@noclip
        when :speed then @speed = (@speed + 1) % 3
        when :hud then @hud = !@hud
        when :lights then RGX::Lights.enabled = !RGX::Lights.enabled
        when :fog then RGX::Lights.fog_enabled = !fog_on? if RGX::Lights.respond_to?(:fog_enabled=)
        when :planes then @hide_planes = !@hide_planes
        when :pictures then @hide_pictures = !@hide_pictures
        end
      end

      def fog_on?
        RGX::Lights.respond_to?(:fog_enabled) ? RGX::Lights.fog_enabled : true
      end

      def heal
        $game_party.members.each(&:recover_all)
        $game_player.refresh
      end

      def add_gold(n = 10_000)
        $game_party.gain_gold(n)
      end

      def reset_tint
        $game_map.screen.start_tone_change(Tone.new(0, 0, 0, 0), 0)
        $game_map.screen.start_flash(Color.new(0, 0, 0, 0), 0)
      end

      # ---- bookmarks --------------------------------------------------------

      def bookmarks
        File.exist?(BOOKMARKS) ? File.read(BOOKMARKS, encoding: "UTF-8").each_line(chomp: true).filter_map do |line|
          id, x, y, d, label = line.split("\t", 5)
          next unless id.to_i > 0
          [id.to_i, x.to_i, y.to_i, d.to_i.nonzero? || 2, label.to_s]
        end : []
      rescue StandardError
        []
      end

      def save_bookmarks(list)
        File.write(BOOKMARKS, list.map { |b| b.join("\t") + "\n" }.join)
      end

      def add_bookmark
        id, x, y, d = here
        list = bookmarks << [id, x, y, d, "#{map_name(id)} (#{x},#{y})"]
        save_bookmarks(list)
      end

      def delete_bookmark(index)
        list = bookmarks
        list.delete_at(index)
        save_bookmarks(list)
      end

      # ---- the menu ---------------------------------------------------------

      def on_off(v); v ? "ON" : "OFF"; end

      def menu_items
        items = [
          ["Teleport...", :teleport, true],
          ["Go back", :back, !@prev.nil?],
          ["Bookmarks...", :bookmarks, true],
          ["Through walls: #{on_off(@noclip)}", :noclip, true],
          ["Speed: #{@speed.zero? ? 'normal' : "+#{@speed}"}", :speed, true],
          ["Lighting: #{on_off(RGX::Lights.enabled)}", :lights, true],
        ]
        items << ["Light fog: #{on_off(fog_on?)}", :fog, true] if RGX::Lights.respond_to?(:fog_enabled=)
        items + [
          ["Game overlays: #{@hide_planes ? 'hidden' : 'shown'}", :planes, true],
          ["Pictures: #{@hide_pictures ? 'hidden' : 'shown'}", :pictures, true],
          ["Reset screen tint", :tint, true],
          ["Heal party", :heal, true],
          ["Gold +10000", :gold, true],
          ["Switches...", :switches, true],
          ["Variables...", :variables, true],
          ["Position readout: #{on_off(@hud)}", :hud, true],
          ["Close", :close, true],
        ]
      end

      def menu_symbols
        menu_items.map { |_, sym, _| sym }
      end

      HINTS = {
        menu: "Testing kit  (F3 or Esc closes; nothing changes until you pick it)",
        bookmarks: "Enter: go / add   Delete: remove   Esc: back",
        switches: "Type an id to jump   Enter: flip   L/R (Q/E): page   Esc: back",
        variables: "Type id to jump  Left/Right: -1/+1 (Shift 10)  Enter: type value",
      }.freeze

      def show_hint(text = nil)
        return unless @help && !@help.disposed?
        text ||= case @sub
                 when MapListWindow
                   "Search: #{@search}_   (#{@sub.item_max} maps; letters/digits, Backspace, Esc)"
                 when BookmarkWindow then HINTS[:bookmarks]
                 when DataWindow
                   if @value
                     "Value for #{@sub.label}: #{@value}_   (Enter sets, Esc cancels)"
                   elsif @jump
                     "Jump to id: #{@jump}_"
                   else
                     HINTS[@sub.kind == :switch ? :switches : :variables]
                   end
                 else HINTS[:menu]
                 end
        @help.set_text(text)
      end

      def open!
        scene = SceneManager.scene
        return false unless scene.is_a?(Scene_Map) && !@open
        @open = true
        @help = Window_Help.new(1)
        @help.z = Z
        @menu = MenuWindow.new(0, @help.height)
        @menu.z = Z
        bind_menu
        show_hint
        true
      end

      def bind_menu
        menu_symbols.each { |sym| @menu.set_handler(sym, method(:"cmd_#{sym}")) }
        @menu.set_handler(:cancel, method(:close))
      end

      def close
        close_sub
        [@menu, @help].each { |w| w.dispose if w && !w.disposed? }
        @menu = @help = nil
        @open = false
        true
      end

      def close_sub
        @sub.dispose if @sub && !@sub.disposed?
        @sub = @value = @jump = nil
      end

      def back_to_menu
        close_sub
        return unless @menu && !@menu.disposed?
        @menu.refresh
        @menu.activate
        show_hint
      end

      def refresh_menu
        @menu.refresh
        @menu.activate
      end

      def sub_rect
        x = MENU_WIDTH
        y = @help.height
        [x, y, Graphics.width - x, Graphics.height - y]
      end

      def open_sub(window)
        @sub = window
        @sub.z = Z
        @sub.set_handler(:cancel, method(:sub_cancel))
        @menu.deactivate
        @sub.activate
        show_hint
      end

      def cmd_teleport
        @search = ""
        w = MapListWindow.new(*sub_rect)
        w.set_handler(:ok, method(:map_chosen))
        open_sub(w)
        w.select([maps.index { |id, *| id == $game_map.map_id } || 0, 0].max)
      end

      def map_chosen
        entry = @sub.entry
        return @sub.activate unless entry
        teleport(entry[0]) || @sub.activate
      end

      def sub_cancel
        if @sub.is_a?(MapListWindow) && !@search.empty?
          self.search = ""
          @sub.activate
        else
          back_to_menu
        end
      end

      def cmd_back
        go_back || refresh_menu
      end

      def cmd_bookmarks
        w = BookmarkWindow.new(*sub_rect)
        w.set_handler(:ok, method(:bookmark_chosen))
        open_sub(w)
      end

      def bookmark_chosen
        if @sub.index == 0
          add_bookmark
          @sub.refresh
          @sub.activate
        else
          b = bookmarks[@sub.index - 1]
          b ? teleport(*b[0, 4]) : @sub.activate
        end
      end

      %i[noclip speed lights fog planes pictures hud].each do |sym|
        define_method(:"cmd_#{sym}") do
          toggle(sym)
          refresh_menu
        end
      end

      def cmd_tint; reset_tint; refresh_menu; end
      def cmd_heal; heal; refresh_menu; end
      def cmd_gold; add_gold; refresh_menu; end
      def cmd_close; close; end

      def cmd_switches; open_data(:switch); end
      def cmd_variables; open_data(:variable); end

      def open_data(kind)
        w = DataWindow.new(kind, *sub_rect)
        w.set_handler(:ok, method(:data_chosen))
        open_sub(w)
      end

      def data_chosen
        if @sub.kind == :switch
          id = @sub.data_id
          $game_switches[id] = !$game_switches[id]
          @sub.redraw_current_item
          @sub.activate
        else
          @value = ""
          @jump = nil
          show_hint
        end
      end

      # ---- per frame --------------------------------------------------------

      # Scene_Map#update while the kit is open: the map stands still and only
      # its sprites are redrawn, so lighting toggles show at once.
      def update_paused(scene)
        Graphics.update
        Input.update
        poll([HOTKEY] + TYPING)
        spriteset = scene.instance_variable_get(:@spriteset)
        spriteset.update if spriteset
        update_hud
        return close if key_trigger?(HOTKEY) || @menu.nil? || @menu.disposed?
        @help.update
        @menu.update
        if @sub
          update_typing
          @sub.update if @sub && !@value
        end
      end

      # After Scene_Map#update while the kit is closed.
      def update_on_map(scene)
        poll([HOTKEY])
        update_hud
        return unless key_trigger?(HOTKEY)
        return if scene.scene_changing? || $game_player.transfer?
        open!
      end

      def update_typing
        case @sub
        when MapListWindow
          text = @search
          text = text[0...-1] if key_repeat?("Backspace")
          text += typed
          self.search = text if text != @search
        when BookmarkWindow
          if key_trigger?("Delete") && @sub.index > 0
            delete_bookmark(@sub.index - 1)
            @sub.refresh
            @sub.select([@sub.index, @sub.item_max - 1].min)
          end
        when DataWindow
          @value ? update_value_entry : update_data_list
        end
      end

      def update_data_list
        if @jump && Graphics.frame_count - @jump_at > JUMP_FRAMES
          @jump = nil
          show_hint
        end
        digits = typed(true).delete("-")
        unless digits.empty?
          @jump = (@jump || "") + digits
          @jump_at = Graphics.frame_count
          @sub.jump_to(@jump.to_i)
          show_hint
        end
        return unless @sub.kind == :variable && @sub.active && !typing_digits?
        step = Input.press?(:SHIFT) ? 10 : 1
        delta = (Input.repeat?(:RIGHT) ? step : 0) - (Input.repeat?(:LEFT) ? step : 0)
        return if delta.zero?
        $game_variables[@sub.data_id] = $game_variables[@sub.data_id].to_i + delta
        Sound.play_cursor
        @sub.redraw_current_item
      end

      def update_value_entry
        v = @value
        v = v[0...-1] if key_repeat?("Backspace")
        typed(true).each_char { |c| v = c == "-" ? (v.start_with?("-") ? v[1..] : "-" + v) : v + c }
        if v != @value
          @value = v
          show_hint
        end
        if Input.trigger?(:C) && !typing_digits?
          $game_variables[@sub.data_id] = @value.to_i unless @value.empty? || @value == "-"
          Sound.play_ok
          finish_value
        elsif Input.trigger?(:B) && !typing_digits?
          Sound.play_cancel
          finish_value
        end
      end

      def finish_value
        @value = nil
        @sub.redraw_current_item
        @sub.activate
        Input.update
        show_hint
      end

      # ---- position readout -------------------------------------------------

      def hud_lines
        m = $game_map
        pl = $game_player
        x, y = pl.x, pl.y
        tiles = (0..3).map { |z| m.tile_id(x, y, z) rescue 0 }
        events = m.events_xy(x, y).map(&:id)
        flags = []
        flags << "through" if @noclip
        flags << "speed +#{@speed}" if @speed > 0
        flags << "lights off" unless RGX::Lights.enabled
        [
          format("Map %03d %s", m.map_id, map_name(m.map_id)),
          format("X %d  Y %d  Dir %d  Region %d  Terrain %d", x, y, pl.direction, m.region_id(x, y), m.terrain_tag(x, y)),
          format("Tiles A %d  B %d  C %d  Shadow %d", *tiles),
          "Events #{events.empty? ? '-' : events.join(',')}  #{flags.join('  ')}",
        ]
      end

      def update_hud
        unless @hud
          @hud_window.dispose if @hud_window && !@hud_window.disposed?
          @hud_window = nil
          return
        end
        if @hud_window.nil? || @hud_window.disposed?
          @hud_window = HudWindow.new
          @hud_lines = nil
        end
        @hud_window.visible = !@open
        @hud_window.place_away_from_player
        lines = hud_lines
        return if lines == @hud_lines
        @hud_lines = lines
        @hud_window.show_lines(lines)
      end

      # The scene is going away (or starting over after F12): drop the windows.
      def scene_ended
        close
        @hud_window.dispose if @hud_window && !@hud_window.disposed?
        @hud_window = nil
      end

      # ---- hooks ------------------------------------------------------------

      def hook(name, &body)
        return false unless Object.const_defined?(name)
        Object.const_get(name).prepend(Module.new(&body))
        true
      end

      def install_hooks
        return if @installed
        return unless defined?(Scene_Map) && defined?(Window_Command) && defined?(Window_Help)
        @installed = true
        define_windows
        hook(:Scene_Map) do
          def start
            RGX::TestKit.scene_ended
            super
          end

          def update
            return RGX::TestKit.update_paused(self) if RGX::TestKit.open?
            super
            RGX::TestKit.update_on_map(self)
          end

          def terminate
            RGX::TestKit.scene_ended
            super
          end
        end
        hook(:Game_Player) do
          def debug_through?
            RGX::TestKit.noclip || super
          end

          def real_move_speed
            super + RGX::TestKit.speed
          end
        end
        hook(:Spriteset_Map) do
          def update(*args)
            super
            kit = RGX::TestKit
            unless kit.hide_planes.nil?
              instance_variables.each do |iv|
                plane = instance_variable_get(iv)
                next unless plane.is_a?(Plane) && !plane.equal?(@parallax) && !plane.disposed?
                plane.visible = !kit.hide_planes
              end
            end
            unless kit.hide_pictures.nil?
              (@picture_sprites || []).each { |s| s.visible = !kit.hide_pictures unless s.disposed? }
            end
          end
        end
      end

      # The windows subclass the game's own, so they exist only once its
      # scripts have run.
      def define_windows
        const_set(:MenuWindow, Class.new(Window_Command) do
          def window_width; RGX::TestKit::MENU_WIDTH; end

          def visible_line_number
            [item_max, (Graphics.height - fitting_height(1)) / line_height - 1].min
          end

          def make_command_list
            RGX::TestKit.menu_items.each { |name, sym, ok| add_command(name, sym, ok) }
          end
        end)

        const_set(:MapListWindow, Class.new(Window_Selectable) do
          def initialize(x, y, w, h)
            @data = RGX::TestKit.maps
            super
            refresh
          end

          def item_max; @data ? @data.size : 0; end
          def entry; @data[index]; end

          def refresh
            @data = RGX::TestKit.maps
            create_contents
            super
          end

          def draw_item(i)
            id, depth, name = @data[i]
            rect = item_rect_for_text(i)
            change_color(id == $game_map.map_id ? system_color : normal_color)
            indent = [depth, 8].min * 12
            draw_text(rect.x + indent, rect.y, 40, line_height, format("%03d", id))
            draw_text(rect.x + indent + 44, rect.y, rect.width - indent - 44, line_height, name)
          end

          def process_cursor_move
            super unless RGX::TestKit.typing?
          end

          def process_handling
            super unless RGX::TestKit.typing?
          end
        end)

        const_set(:BookmarkWindow, Class.new(Window_Command) do
          def initialize(x, y, w, h)
            @w = w
            @h = h
            super(x, y)
          end

          def window_width; @w; end
          def window_height; @h; end

          def make_command_list
            add_command("+ Bookmark this spot", :add)
            RGX::TestKit.bookmarks.each_with_index do |(id, x, y, _, label), i|
              add_command(format("%03d %s", id, label.empty? ? "(#{x},#{y})" : label), :go, true, i)
            end
          end

          def process_handling
            super unless RGX::TestKit.typing?
          end
        end)

        const_set(:DataWindow, Class.new(Window_Selectable) do
          attr_reader :kind

          def initialize(kind, x, y, w, h)
            @kind = kind
            @base = 0
            super(x, y, w, h)
            set_handler(:pagedown, method(:next_page))
            set_handler(:pageup, method(:prev_page))
            refresh
            select(0)
          end

          def names
            @kind == :switch ? $data_system.switches : $data_system.variables
          end

          def total; [names.size - 1, 0].max; end
          def item_max; [[total - @base, RGX::TestKit::DATA_PAGE].min, 0].max; end
          def data_id; @base + index + 1; end
          def label; format("%04d %s", data_id, RGX::TestKit.tr(names[data_id])); end

          def refresh
            create_contents
            super
          end

          def show_page(base, row)
            @base = base.clamp(0, [((total - 1) / RGX::TestKit::DATA_PAGE) * RGX::TestKit::DATA_PAGE, 0].max)
            refresh
            select(row.clamp(0, [item_max - 1, 0].max))
            activate
          end

          def next_page; show_page(@base + RGX::TestKit::DATA_PAGE, index); end
          def prev_page; show_page(@base - RGX::TestKit::DATA_PAGE, index); end

          def jump_to(id)
            id = id.clamp(1, [total, 1].max)
            page = RGX::TestKit::DATA_PAGE
            show_page((id - 1) / page * page, (id - 1) % page)
          end

          def draw_item(i)
            id = @base + i + 1
            rect = item_rect_for_text(i)
            value = @kind == :switch ? ($game_switches[id] ? "ON" : "OFF") : $game_variables[id].to_s
            change_color(normal_color)
            draw_text(rect.x, rect.y, rect.width - 90, line_height,
                      format("%04d %s", id, RGX::TestKit.tr(names[id])))
            change_color(@kind == :switch && $game_switches[id] ? crisis_color : system_color)
            draw_text(rect.x + rect.width - 90, rect.y, 90, line_height, value, 2)
          end

          def process_cursor_move
            super unless RGX::TestKit.typing_digits?
          end

          def process_handling
            super unless RGX::TestKit.typing_digits?
          end
        end)

        const_set(:HudWindow, Class.new(Window_Base) do
          def initialize
            w = 330
            super(Graphics.width - w, 0, w, RGX::TestKit::HUD_LINE * 4 + standard_padding * 2)
            self.z = RGX::TestKit::Z - 10
            self.back_opacity = 160
          end

          # Top right, or top left while the player is under the top right.
          def place_away_from_player
            right = Graphics.width - width
            under = $game_player.screen_x > right - 16 && $game_player.screen_y < height + 48
            self.x = under ? 0 : right
          end

          def show_lines(lines)
            contents.clear
            contents.font.size = 16
            change_color(normal_color)
            lines.each_with_index { |l, i| draw_text(0, i * RGX::TestKit::HUD_LINE, contents_width, RGX::TestKit::HUD_LINE, l) }
          end
        end)
      end
    end
  end

  singleton_class.prepend(Module.new do
    def install_hooks
      super
    ensure
      RGX::TestKit.install_hooks
    end
  end)
end
