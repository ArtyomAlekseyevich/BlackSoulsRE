# Dynamic lighting for maps.
#
# The map (tiles, characters, anything in the map's viewport) is multiplied by
# a light map: an ambient level plus every light, with soft shadows from wall
# tiles and characters for lights that cast them. Pictures, timers, windows
# and messages are drawn after it and stay as they are. Screen tone, flashes
# and fades work on top as before. A map with no lights and no ambient costs
# nothing.
#
# Lights come from three places:
#
# 1. Light files from mods: `Lights/MapNNN.toml` (NNN = map id, at least
#    three digits), loaded when the player enters the map. The format is
#    documented in `rgx_core::lights` (crates/core/src/lights.rs); in short:
#
#      ambient = "#283048"   # colour of unlit areas
#      darkness = 0.75       # 0 = map as drawn, 1 = unlit areas are `ambient`
#      glow = 0.35           # haze around bright lights
#      shadows = false       # default for lights below
#      occluders = "walls"   # "walls" (tiles A3/A4), "impassable" or "none"
#      shadow_length = 0.5   # how far shadows reach; 1 = line of sight
#      bounce = 0.5          # light spilling off lit surfaces around them
#      bloom = 0.3           # glow around very bright pixels
#      relief = 0.3          # surface relief under raking light
#      contact = 0.35        # soft shadow where floors meet walls
#      exposure = 1.0        # multiplies all light
#      saturation = 1.0      # colour grade of the lit map, with
#      contrast = 1.0        # contrast; 1 leaves it unchanged
#      character_shadows = true  # the player and solid characters cast shadows too
#      overlays = "replace"  # or "keep": see the game's own overlays below
#
#      [sky]                 # what shines through windows, and over the
#      color = "#fff4e0"     # whole map when it is outdoors
#      intensity = 1.0       # 0 = no sky light (night, underground)
#      direction = 105       # degrees the light travels in; 90 = down
#      outdoor = false       # true: the sun or moon lights the whole map
#      shadows = true        # whether that sun casts shadows
#
#      [[light]]
#      x = 12                # tile column; the light sits at the tile's centre
#      y = 8
#      radius = 4.5          # tiles
#      color = "#ffb060"
#      flicker = 0.3
#      # also: id, intensity, falloff, pulse, pulse_period, size, shadows,
#      # cone = { direction = 90, spread = 70, softness = 20 },
#      # follow = "player" or an event id, offset = [px, py], switch = n,
#      # height = 1.0 (tiles above the floor),
#      # shaft = { width = 1, glass = 1, rise = 0, spread = 0.12 } for
#      # parallel rays from a sill at x, y travelling in cone.direction
#      sprite = { name = "!Flame", index = 0, direction = 2, animate = true }
#                            # a fixture: this character graphic is drawn on
#                            # the light's tile so the light has a source
#
#      [[graphic]]           # a light on every event showing this graphic
#      name = "!Flame"       # character file name; optional index = 0..7
#      radius = 4
#      color = "#ff9a40"
#      flicker = 0.35
#
#      [[window]]            # a window in a wall: the engine draws it and
#      x = 7                 # sky light falls through it onto the floor
#      y = 2                 # tile of its bottom-left corner on the wall
#      width = 1             # tiles
#      height = 2
#      style = "arched"      # "arched", "square", "slit", "round", or "none"
#                            # when the map's art already shows a window
#      drop = 1              # tiles from its bottom edge down to the floor
#                            # (wall and furniture against it): not lit, and
#                            # the light lands further out the higher it is
#      length = 5            # how far into the room the light reaches
#      # also: id, direction, color, intensity (times the sky's), shadows,
#      # switch = n (the window is there only while the switch is ON)
#
# 2. Event comments: an event whose active page has a comment containing
#
#      <light radius=3 color=#ffb060 flicker=0.3>
#
#    gets a light that follows it and comes and goes with the page. Any
#    light setting can be given as key=value (lists comma-separated:
#    offset=0,-8 cone=90,60,20); `shadows` and booleans take 1/0/true/false.
#
# 3. Scripts, through RGX::Lights:
#
#      RGX::Lights.ambient = [40, 48, 72]       # or a Color; [r, g, b, darkness]
#      RGX::Lights.darkness = 0.7
#      RGX::Lights.add(:lamp, x: 10, y: 6, radius: 4, color: "#ffd090", flicker: 0.2)
#      RGX::Lights.add(:lantern, follow: :player, radius: 3, intensity: 0.8, height: 0.5)
#      RGX::Lights.add(:beam, follow: 5, cone: [90, 50], radius: 6)
#      RGX::Lights.remove(:lamp)
#      RGX::Lights.clear                         # script lights and ambient
#      RGX::Lights.enabled = false               # everything off
#
#    Script lights are dropped when the player changes map, except those
#    following the player. Script ambient settings override the file's until
#    `clear` or `ambient = nil`.
#
# Positions are map tiles (fractions allowed); `follow:` attaches a light to
# the player (`:player`) or an event id. Flicker and pulse are computed from
# the frame counter, so the same frame always looks the same.
#
# Windows and fixtures are sprites in the map's viewport, so they scroll with
# the map and are lit like the rest of it: a window lies on its wall under
# the characters, a fixture stands among them like an event. They are made
# when the player enters the map (and again whenever the game rebuilds the
# map's sprites), and hidden while their switch is off or lighting is
# disabled. On an outdoor map the sky is one more light, the sun, whose
# shadows are `shadow_length` long. The glass of a window the engine draws
# glows in the window's light; the frame around it does not. Characters
# throw soft contact shadows on the ground under their feet, nudged away
# from the lights that light them most: the player, followers and events
# that show a character cell with something solid drawn in it. Objects (`!`
# file names), tiles, empty cells, stains or glows painted in translucent
# pixels, events drawn below characters and events pinned to one picture
# (direction fix: a pose, a body lying on the floor) throw none.
#
# Games often paint light and darkness themselves with a full-screen plane
# over the map (a fog script): painted darkness, light rays, mist. On a map
# with a light file the lighting does that job, so those overlay planes are
# not drawn at all; mist is better done with the file's [fog], which is lit
# by the map's lights. An overlay plane is a Plane outside any viewport that
# sorts above the map's viewport and below z 50 (pictures and weather), or
# one inside the map's viewport at z 0 or more (the parallax is below
# that). The planes themselves are not changed, and with
# `overlays = "keep"` in the file, lighting disabled, or no light file,
# they are drawn as the game asks.
#
# The file format, what a window's light looks like, the window pictures,
# flicker and the merging of wall tiles into shadow rectangles live in Rust
# (`rgx_core::lights`, `rgx_core::windowart`), where they are tested and an
# editor can share them.

module RGX
  module Lights
    TILE = 32
    DEG = Math::PI / 180
    # Light settings with their defaults, shared by files, comments and `add`.
    DEFAULTS = {
      "radius" => 3.0, "color" => [255, 255, 255], "intensity" => 1.0, "falloff" => 1.0,
      "flicker" => 0.0, "pulse" => 0.0, "pulse_period" => 120.0, "size" => 0.2,
      "offset" => [0, 0], "height" => 1.0,
    }.freeze
    WHITE = [255, 255, 255].freeze
    # Record values for a light that is not a shaft.
    NO_SHAFT = [0, 0, 0, 0, 0, 0].freeze
    # Numbers per light in the record.
    LIGHT_SIZE = 22
    # Light kinds in the record.
    POINT = 0
    SHAFT = 1
    SUN = 2
    # Sort depth of the sprites the lighting adds to the map. A window sits
    # with the lowest characters (z 0, as events below the player) at the y
    # of its bottom edge: over the ground tiles, under anything standing in
    # front of the wall. A fixture is an ordinary character (z 100).
    WINDOW_Z = 0
    FIXTURE_Z = 100
    # Planes outside viewports at this z or above are over the map's pictures
    # and weather, not part of the map.
    OVERLAY_TOP = 50
    # Frames each pattern of an animated fixture is shown.
    FIXTURE_FRAMES = 12

    @enabled = true
    @script = {}
    @ambient = nil
    @darkness = nil
    @map_id = nil
    @file = nil
    @tags = {}.compare_by_identity
    @graphic = {}
    @walls = nil
    @viewport = nil
    @sprites = nil
    @sprites_viewport = nil
    @art = {}
    @solid = {}

    class << self
      attr_reader :enabled
      attr_accessor :viewport

      def enabled=(v)
        @enabled = v ? true : false
      end

      # Colour of unlit areas: a Color, [r, g, b], [r, g, b, darkness], or
      # nil to go back to the map's light file.
      def ambient=(v)
        case v
        when nil then @ambient = @darkness = nil
        when Color then @ambient = [v.red, v.green, v.blue]
        when Numeric then @darkness = v.to_f.clamp(0.0, 1.0)
        else
          a = color(v)
          @ambient = a
          @darkness = v[3].to_f.clamp(0.0, 1.0) if v.is_a?(Array) && v.size >= 4
        end
      end

      # 0 shows the map as drawn, 1 makes unlit areas the ambient colour.
      def darkness=(v)
        @darkness = v && v.to_f.clamp(0.0, 1.0)
      end

      def ambient
        @ambient || setting("ambient") || WHITE
      end

      def darkness
        @darkness || setting("darkness") || 0.0
      end

      def add(id, x: nil, y: nil, radius: 3, color: WHITE, intensity: 1.0, flicker: 0, pulse: 0,
              pulse_period: 120, cone: nil, shadows: nil, follow: nil, falloff: 1.0, size: 0.2,
              offset: [0, 0], switch: nil, height: 1.0)
        raise ArgumentError, "a light needs x and y, or follow:" if follow.nil? && (x.nil? || y.nil?)
        spec = {
          "x" => x.to_f, "y" => y.to_f, "radius" => radius.to_f, "color" => color(color),
          "intensity" => intensity.to_f, "flicker" => flicker.to_f, "pulse" => pulse.to_f,
          "pulse_period" => pulse_period.to_f, "falloff" => falloff.to_f, "size" => size.to_f,
          "offset" => offset, "switch" => switch, "height" => height.to_f,
        }
        spec["cone"] = cone if cone
        spec["shadows"] = shadows unless shadows.nil?
        spec["follow"] = follow.to_s == "player" ? "player" : follow.to_i if follow
        @script[id.to_s] = prepare("script:#{id}", spec)
        id
      end

      def remove(id)
        @script.delete(id.to_s) ? true : false
      end

      def [](id)
        @script[id.to_s]
      end

      def clear
        @script.clear
        @ambient = @darkness = nil
      end

      # Drawable protocol: the lighting sits after everything in the map's
      # viewport, so pictures, windows and messages are not lit.
      def disposed?; false; end

      # Called when the game restarts (F12): start over.
      def dispose
        clear
        drop_sprites
        drop_art
        @map_id = @file = @viewport = nil
      end

      def rgx_collect(items)
        return unless active?
        v = @viewport
        items << [[v.z, 0, v.rgx_seq, Float::INFINITY, -1, 0], self, 0]
      end

      # Whether a lighting command may be drawn this frame.
      def active?
        return false unless @enabled && defined?($game_map) && $game_map
        v = @viewport
        return false unless v && !v.disposed? && v.visible
        sync_map
        !@map_id.nil?
      end

      # ---- the game's own overlays -------------------------------------------

      # Whether the lighting stands in for the game's overlay planes: on
      # every map with a light file, unless it says `overlays = "keep"`.
      def replaces_overlays?
        active? && !@file.nil? && !setting("keep_overlays")
      end

      # What to do with `plane` this frame: nil draws it as the game asks
      # and :drop leaves it out.
      def overlay_rule(plane)
        v = @viewport
        pv = plane.viewport
        z = plane.z
        if pv.nil?
          return nil unless z < OVERLAY_TOP && ([z, plane.rgx_seq] <=> [v.z, v.rgx_seq]) > 0
        else
          return nil unless pv.equal?(v) && z >= 0
        end
        :drop
      end

      # The field order is the contract with `decode_lighting` in the
      # engine's draw module.
      def rgx_emit(buf, _pass)
        lights = active_lights
        amb = ambient
        dark = darkness
        mult = amb.map { |c| 1.0 - dark + dark * c / 255.0 }
        sky = setting("sky")
        sun = sky && sky["outdoor"] && sky["intensity"] > 0
        if lights.empty? && !sun && mult.all? { |m| m >= 0.999 } && fog_numbers[0] <= 0
          return if @file.nil? || @file[3].empty?
        end
        v = @viewport
        r = v.rect
        vx, vy = r.x - v.ox, r.y - v.oy
        frame = Graphics.frame_count
        shadow_length = setting("shadow_length") || 0.5
        shadowing = false
        out = []
        lights.each do |l|
          pos = position(l, vx, vy) or next
          k = flicker(l["seed"], frame, l["flicker"])
          intensity = l["intensity"] * k * pulse(frame, l["pulse"], l["pulse_period"])
          shaft = l["shaft"]
          radius = l["radius"] * TILE
          radius *= 1.0 - 0.12 * (1.0 - k) unless shaft
          cone = l["cone"] || [0.0, 0.0, 0.0]
          shadows = l.key?("shadows") ? l["shadows"] : setting("shadows")
          shadowing ||= shadows
          c = l["color"]
          out.push(l["key"], pos[0], pos[1], radius, c[0], c[1], c[2], intensity, l["falloff"],
                   cone[0], cone[1], cone[2], shadows ? 1 : 0, l["size"] * TILE, l["height"] * TILE,
                   shaft ? SHAFT : POINT)
          if shaft
            # A window the engine draws glows where its glass is.
            w = l["window"]
            pane = w && w["style"] ? window_art(w["style"], w["pw"], w["ph"], true).rgx_id : 0
            out.push(*shaft, pane, pane > 0 ? w["pw"] : 0)
          else
            out.concat(NO_SHAFT)
          end
        end
        if sun
          # The sun or moon over an outdoor map; its radius is how long
          # shadows are.
          c = sky["color"]
          shadowing ||= sky["shadows"]
          out.push(@file[4], 0, 0, shadow_length * 96, c[0], c[1], c[2], sky["intensity"], 1.0,
                   sky["direction"] * DEG, 0, 0, sky["shadows"] ? 1 : 0, 6, TILE, SUN, *NO_SHAFT)
        end
        occ, faces = shadowing ? occluders(r) : [[], []]
        cast = shadowing && setting("character_shadows") ? casters(r, vx, vy) : []
        ox = vx - $game_map.display_x * TILE
        oy = vy - $game_map.display_y * TILE
        # The map's size, unless it loops and so has no edges.
        looping = $game_map.loop_horizontal? || $game_map.loop_vertical?
        size = looping ? [0, 0] : [$game_map.width * TILE, $game_map.height * TILE]
        buf.push(16, *mult, setting("glow") || 0.35, shadow_length,
                 r.x, r.y, r.width, r.height, ox, oy, *size,
                 setting("bounce") || 0, setting("bloom") || 0, setting("relief") || 0,
                 setting("contact") || 0, setting("exposure") || 1, setting("saturation") || 1,
                 setting("contrast") || 1, frame,
                 *ambience_numbers, *fog_numbers,
                 occ.size / 4, *occ, faces.size / 4, *faces, cast.size / 8, *cast,
                 out.size / LIGHT_SIZE, *out)
      end

      # ---- map changes ----------------------------------------------------

      def sync_map
        id = $game_map.map_id.to_i
        enter_map(id) if id != @map_id && id > 0
      end

      def enter_map(id)
        @map_id = id
        @tags.clear
        @graphic.clear
        @walls = nil
        @leafy = nil
        @leafy_tiles = nil
        @script.select! { |_, l| l["follow"] == "player" }
        drop_sprites
        drop_art
        @file = load_file(id)
      end

      def file_path(id)
        format("Lights/Map%03d.toml", id)
      end

      # [settings, [light, ...], [graphic rule, ...], [window, ...], the
      # sun's id] or nil when the map has no light file.
      def load_file(id)
        text = RGX.read_file(file_path(id)) or return nil
        settings, list, problems, graphics, windows = RGX.light_file(text.force_encoding("UTF-8").scrub)
        problems.each { |p| RGX.log("#{file_path(id)}: #{p}") }
        RGX.log("lights: #{file_path(id)}, #{list.size} lights, #{graphics.size} graphic rules, " \
                "#{windows.size} windows")
        # A window's light is named "window:<id>" already.
        windows.each do |w|
          next unless w["light"]
          w["light"] = prepare(w["light"]["id"], w["light"])
          w["light"]["window"] = w
        end
        [settings, list.map { |l| prepare("file:#{l['id']}", l) }, graphics, windows,
         RGX.light_seed("sky") & 0xffffff]
      rescue ArgumentError => e
        RGX.log("#{file_path(id)}: #{e.message}")
        nil
      end

      def setting(key)
        @file && @file[0][key]
      end

      # Wind, ground blend, clouds, motes (0 none, 1 pollen, 2 fireflies),
      # water glints and falling leaves, as the renderer reads them.
      def ambience_numbers
        a = setting("ambience")
        return [0, 0, 0, 0, 0, 0] unless a
        [a["wind"], a["blend_ground"] ? 1 : 0, a["clouds"], a["motes"], a["water"] ? 1 : 0, a["leaves"]]
      end

      # Density, colour (0..255), billow scale, drift speed, height (tiles)
      # and glow of the map's fog; density 0 when it has none or the fog is
      # turned off.
      def fog_numbers
        f = setting("fog")
        return [0, 0, 0, 0, 1, 1, 1, 1] unless f && @fog_enabled != false
        c = f["color"]
        [f["density"], c[0], c[1], c[2], f["scale"], f["speed"], f["height"], f["glow"]]
      end

      # Whether fog from light files is drawn (true unless turned off).
      def fog_enabled
        @fog_enabled != false
      end

      def fog_enabled=(v)
        @fog_enabled = v ? true : false
      end

      # ---- lights -----------------------------------------------------------

      # Fills in defaults and the numbers the renderer needs once.
      def prepare(name, spec)
        l = DEFAULTS.merge(spec)
        l["seed"] = RGX.light_seed(name)
        # The renderer's id for interpolation; exact in a 32-bit float.
        l["key"] = l["seed"] & 0xffffff
        if l["shaft"]
          # Light through an opening only has a direction.
          direction = l["cone"] ? cone_of(l["cone"])[0] : 90.0
          l["cone"] = [direction * DEG, 0.0, 0.0]
        elsif (c = l["cone"])
          # Degrees in, radians and half the spread out.
          direction, spread, softness = cone_of(c)
          l["cone"] = [direction * DEG, spread * DEG / 2, softness * DEG]
        end
        l
      end

      # [direction, spread, softness] in degrees from an array or a hash.
      def cone_of(c)
        c = [c[:direction] || c["direction"] || 90, c[:spread] || c["spread"] || 60, c[:softness] || c["softness"] || 15] if c.is_a?(Hash)
        c = [c] if c.is_a?(Numeric)
        [(c[0] || 90).to_f, (c[1] || 60).to_f, (c[2] || 15).to_f]
      end

      def active_lights
        list = []
        if @file
          list.concat(@file[1])
          @file[3].each { |w| list << w["light"] if w["light"] }
        end
        list.concat(@script.values)
        event_lights(list)
        list.select { |l| switch_on?(l["switch"]) }
      end

      def switch_on?(s)
        s.nil? || ($game_switches && $game_switches[s.to_i]) ? true : false
      end

      # Lights from `<light ...>` comments on the events' active pages, and
      # from the light file's [[graphic]] rules.
      def event_lights(list)
        rules = @file ? @file[2] : []
        $game_map.events.each do |id, ev|
          page_list = ev.list or next
          next if ev.instance_variable_get(:@erased)
          lights = (@tags[page_list] ||= tag_lights(id, page_list))
          list.concat(lights) unless lights.empty?
          next if rules.empty? || ev.transparent
          name = ev.character_name
          next if name.nil? || name.empty?
          index = ev.character_index
          rules.each_with_index do |rule, i|
            next unless rule["name"] == name && (rule["index"].nil? || rule["index"] == index)
            list << (@graphic[[id, i]] ||= prepare("graphic:#{@map_id}:#{id}:#{i}", rule.merge("follow" => id)))
          end
        end
      end

      def tag_lights(id, page_list)
        text = page_list.select { |c| c.code == 108 || c.code == 408 }.map { |c| c.parameters[0].to_s }.join("\n")
        text.scan(/<light\b([^>]*)>/i).each_with_index.map do |(attrs), i|
          spec = parse_tag(attrs)
          spec["follow"] = id
          prepare("event:#{@map_id}:#{id}:#{i}", spec)
        end
      end

      # `radius=3 color=#ffb060 offset=0,-8` into a settings hash.
      def parse_tag(attrs)
        spec = {}
        attrs.scan(/(\w+)\s*=\s*("[^"]*"|\S+)/) do |key, raw|
          raw = raw.delete('"')
          key = key.downcase
          spec[key] =
            case key
            when "color" then color(raw)
            when "shadows" then !%w[0 false off no].include?(raw.downcase)
            when "offset", "cone" then raw.split(",").map(&:to_f)
            when "switch" then raw.to_i
            else raw.to_f
            end
        end
        spec
      end

      # Screen position, or nil when what it follows is gone.
      def position(l, vx, vy)
        dx, dy = l["offset"]
        f = l["follow"]
        if f
          ch = f == "player" ? $game_player : $game_map.events[f.to_i]
          return nil unless ch
          x = $game_map.adjust_x(ch.real_x) * TILE + TILE / 2
          y = $game_map.adjust_y(ch.real_y) * TILE + TILE / 2 - ch.jump_height
        else
          x = $game_map.adjust_x(l["x"]) * TILE + TILE / 2
          y = $game_map.adjust_y(l["y"]) * TILE + TILE / 2
        end
        [x + vx + dx.to_f, y + vy + dy.to_f]
      end

      # ---- windows and fixtures -----------------------------------------------
      # The windows the engine draws and the graphics of lights with a
      # `sprite` are ordinary sprites in the map's viewport. They are made
      # when the map or its spriteset changes and placed every frame.

      def update_sprites
        v = @viewport
        return drop_sprites unless v && !v.disposed? && defined?($game_map) && $game_map
        sync_map
        build_sprites(v) unless @sprites && @sprites_viewport.equal?(v)
        return if @sprites.empty?
        map = $game_map
        frame = Graphics.frame_count
        @sprites.each do |sprite, d|
          on = @enabled && switch_on?(d["switch"])
          if on && d.key?("px")
            sprite.x = map.adjust_x(d["px"] / TILE) * TILE
            sprite.y = map.adjust_y((d["py"] + d["ph"]) / TILE) * TILE
          elsif on
            on = place_fixture(sprite, d, frame)
          end
          sprite.visible = on
        end
      end

      def build_sprites(viewport)
        drop_sprites
        @sprites_viewport = viewport
        @sprites = []
        return unless @file
        @file[3].each do |w|
          next unless w["style"]
          s = Sprite.new(viewport)
          s.bitmap = window_art(w["style"], w["pw"], w["ph"])
          s.oy = w["ph"]
          s.z = WINDOW_Z
          @sprites << [s, w]
        end
        @file[1].each do |l|
          fx = l["sprite"] or next
          bitmap = fixture_bitmap(fx["name"]) or next
          s = Sprite.new(viewport)
          s.bitmap = bitmap
          s.z = FIXTURE_Z
          @sprites << [s, l]
        end
      end

      def drop_sprites
        @sprites.each { |s, _| s.dispose } if @sprites
        @sprites = @sprites_viewport = nil
      end

      def drop_art
        @art.each_value(&:dispose)
        @art.clear
        @solid.clear
      end

      # A window's picture, or with `glow` the mask of its glass, shared by
      # windows of the same style and size and kept while the map is.
      def window_art(style, w, h, glow = false)
        b = @art[[style, w, h, glow]]
        return b if b && !b.disposed?
        b = Bitmap.new(w, h)
        RGX.light_window_art(style, w, h, glow).each_slice(4) { |x, y, run, c| RGX.bmp_fill(b.rgx_id, x, y, run, 1, c) }
        @art[[style, w, h, glow]] = b
      end

      def fixture_bitmap(name)
        Cache.character(name)
      rescue StandardError => e
        RGX.log("lights: sprite #{name.inspect}: #{e.message}")
        nil
      end

      # Shows one cell of the character sheet with its bottom centre at the
      # bottom centre of the light's tile, as an event's graphic would be.
      # False when the light follows something that is gone.
      def place_fixture(sprite, l, frame)
        fx = l["sprite"]
        name = fx["name"]
        if sprite.bitmap.disposed?
          sprite.bitmap = fixture_bitmap(name) or return false
        end
        f = l["follow"]
        if f
          ch = f == "player" ? $game_player : $game_map.events[f.to_i]
          return false unless ch
          x, y = ch.real_x, ch.real_y
        else
          x, y = l["x"], l["y"]
        end
        bitmap = sprite.bitmap
        sign = name[/^[\!\$]./]
        if sign && sign.include?("$")
          cw = bitmap.width / 3
          cell_h = bitmap.height / 4
        else
          cw = bitmap.width / 12
          cell_h = bitmap.height / 8
        end
        index = fx["index"]
        pattern = fx["animate"] ? frame / FIXTURE_FRAMES % 3 : 1
        sx = (index % 4 * 3 + pattern) * cw
        sy = (index / 4 * 4 + (fx["direction"] - 2) / 2) * cell_h
        sprite.src_rect.set(sx, sy, cw, cell_h)
        sprite.ox = cw / 2
        sprite.oy = cell_h
        sprite.x = $game_map.adjust_x(x) * TILE + TILE / 2
        sprite.y = $game_map.adjust_y(y) * TILE + TILE
        true
      end

      # ---- flicker and pulse --------------------------------------------------
      # Both are computed by the engine from the frame number (see
      # `rgx_core::lights`), so the same frame always looks the same.

      def flicker(seed, frame, amount)
        amount > 0 ? RGX.light_flicker(seed, frame, amount) : 1.0
      end

      def pulse(frame, amount, period)
        amount > 0 ? RGX.light_pulse(frame, amount, period) : 1.0
      end

      def color(v)
        case v
        when Color then [v.red, v.green, v.blue]
        when Array then v[0, 3].map { |c| c.to_f.clamp(0, 255) }
        when String
          hex = v.delete("#")
          hex.size == 6 ? [hex[0, 2], hex[2, 2], hex[4, 2]].map { |h| h.to_i(16) } : WHITE
        else WHITE
        end
      end

      # ---- shadows ----------------------------------------------------------

      # Occluder rectangles in map pixels near the view, flattened: the
      # walls, and the parts of them that are faces.
      def occluders(view)
        map = $game_map
        return [[], []] if map.loop_horizontal? || map.loop_vertical?
        @walls ||= wall_rects
        return @walls if @walls[0].size <= 1024
        # Only those that can shade what is on screen.
        m = 12 * TILE
        x0 = map.display_x * TILE - m
        y0 = map.display_y * TILE - m
        x1 = x0 + view.width + 2 * m
        y1 = y0 + view.height + 2 * m
        @walls.map do |list|
          out = []
          list.each_slice(4) do |x, y, w, h|
            out.push(x, y, w, h) if x + w >= x0 && y + h >= y0 && x <= x1 && y <= y1
          end
          out
        end
      end

      # The characters that throw shadows, flattened: for each an id, the
      # screen position of its feet, and the bitmap and cell it is drawn
      # from. These are the player, its followers and the events, each
      # only while it shows a character cell with a body drawn in it.
      def casters(view, vx, vy)
        map = $game_map
        m = 12 * TILE
        out = []
        list = [[$game_player, 1]]
        followers = $game_player.followers if $game_player.respond_to?(:followers)
        if followers.respond_to?(:visible_folloers)
          followers.visible_folloers.each_with_index { |f, i| list << [f, 2 + i] }
        end
        map.events.each { |id, ev| list << [ev, 1000 + id] if stands?(ev) }
        list.each do |ch, id|
          next if ch.nil? || ch.transparent || ch.instance_variable_get(:@erased)
          x = ch.screen_x
          # On the ground, also in the middle of a jump.
          y = ch.screen_y + ch.jump_height
          next if x < -m || y < -m || x > view.width + m || y > view.height + m
          cell = solid_cell(ch) or next
          out.push(id, x + vx, y + vy, *cell)
        end
        out
      end

      # Whether an event is a character standing on the floor, as opposed
      # to something drawn under the characters or an event pinned to one
      # picture of its sheet (a pose, a body lying on the floor, a prop).
      def stands?(ev)
        return false if ev.respond_to?(:priority_type) && ev.priority_type.to_i == 0
        !ev.instance_variable_get(:@direction_fix)
      end

      # The bitmap and cell (bitmap id, x, y, w, h) a character is drawn
      # from now, or nil when what it shows throws no shadow: no graphic, a
      # tile, an object, an empty cell, or only translucent pixels. Worked
      # out once per cell and kept while the map is.
      def solid_cell(ch)
        name = ch.character_name
        return nil if name.nil? || name.empty? || name.start_with?("!")
        return nil if ch.respond_to?(:tile_id) && ch.tile_id.to_i > 0
        return nil if ch.respond_to?(:opacity) && ch.opacity.to_i <= 0
        pattern = ch.pattern.to_i
        pattern = 1 unless pattern.between?(0, 2)
        key = [name, ch.character_index.to_i, ch.direction.to_i, pattern]
        @solid[key] = cell_of(*key) || false unless @solid.key?(key)
        cell = @solid[key] or return nil
        bitmap = fixture_bitmap(name) or return nil
        [bitmap.rgx_id, *cell]
      end

      def cell_of(name, index, direction, pattern)
        bitmap = fixture_bitmap(name) or return nil
        sign = name[/^[\!\$]./]
        if sign && sign.include?("$")
          cw = bitmap.width / 3
          cell_h = bitmap.height / 4
        else
          cw = bitmap.width / 12
          cell_h = bitmap.height / 8
        end
        sx = (index % 4 * 3 + pattern) * cw
        sy = (index / 4 * 4 + (direction - 2) / 2) * cell_h
        RGX.light_caster(bitmap.rgx_id, sx, sy, cw, cell_h) ? [sx, sy, cw, cell_h] : nil
      end

      # Merged rectangles, in map pixels, of the tiles that cast shadows,
      # and of those among them that are wall faces (known only for wall
      # tiles: the odd rows of kinds in groups A3 and A4).
      def wall_rects
        map = $game_map
        mode = setting("occluders") || "walls"
        return [[], []] if mode == "none"
        w, h = map.width, map.height
        cells = "\0".b * (w * h)
        faces = "\0".b * (w * h)
        if mode == "impassable"
          h.times do |y|
            w.times do |x|
              blocked = [2, 4, 6, 8].none? { |d| map.passable?(x, y, d) }
              cells.setbyte(y * w + x, 1) if blocked
            end
          end
        else
          data = map.data
          leafy = "\0".b * (w * h)
          h.times do |y|
            w.times do |x|
              t = data[x, y, 0].to_i
              next unless t >= 4352 && t < 8192
              kind = (t - 2048) / 48
              row = kind < 80 ? (kind - 48) / 8 : (kind - 80) / 8
              # A forest is no wall, whether drawn as one (tree crowns as
              # the top, trunks as the face) or as trees painted over one:
              # light falls through the leaves. So is the face under it.
              if leafy_wall?(kind) || leafy_cover?(data, x, y) ||
                 (row.odd? && y > 0 && leafy.getbyte((y - 1) * w + x) == 1)
                leafy.setbyte(y * w + x, 1)
                next
              end
              cells.setbyte(y * w + x, 1)
              faces.setbyte(y * w + x, 1) if row.odd?
            end
          end
        end
        [cells, faces].map { |c| RGX.light_rects(w, h, c).map { |v| v * TILE } }
      end

      # Whether wall autotile `kind` (48..127, groups A3 and A4) is foliage:
      # mostly green in the tileset's art. A face counts when the top above
      # it in the sheet does (a crown's face is its trunks). Kept per map.
      def leafy_wall?(kind)
        @leafy ||= {}
        return @leafy[kind] if @leafy.key?(kind)
        top = kind < 80 ? (kind - 48) / 8 : (kind - 80) / 8
        @leafy[kind] = top.odd? ? leafy_wall?(kind - 8) : leafy_art?(kind)
      end

      # Whether the upper layers at x, y hold foliage (B to E tiles).
      def leafy_cover?(data, x, y)
        [1, 2].any? do |z|
          id = data[x, y, z].to_i
          id > 0 && id < 1024 && leafy_tile?(id)
        end
      end

      def leafy_tile?(id)
        @leafy_tiles ||= {}
        return @leafy_tiles[id] if @leafy_tiles.key?(id)
        name = $game_map.tileset&.tileset_names&.[](5 + id / 256)
        bitmap = (name && !name.empty? && Cache.tileset(name)) rescue nil
        return @leafy_tiles[id] = false unless bitmap
        n = id % 256
        x0 = (n % 8 + n / 128 * 8) * 32
        y0 = n % 128 / 8 * 32
        @leafy_tiles[id] = leafy_pixels?(bitmap, x0, y0, 32, 32, 0.5)
      end

      # Whether most of the area is opaque green leaves (and it is mostly
      # opaque at all, with `cover` the share it must fill).
      def leafy_pixels?(bitmap, x0, y0, wd, hg, cover = 0.0)
        opaque = leaf = total = 0
        (y0...y0 + hg).step(2) do |y|
          (x0...x0 + wd).step(2) do |x|
            total += 1
            c = bitmap.get_pixel(x, y)
            next if c.alpha < 128
            opaque += 1
            leaf += 1 if c.green > c.blue + 12 && c.green + 6 >= c.red && c.green > 40
          end
        end
        opaque > total * cover && opaque > 0 && leaf > opaque * 0.55
      end

      def leafy_art?(kind)
        ts = $game_map.tileset
        a3 = kind < 80
        name = ts && ts.tileset_names[a3 ? 2 : 3]
        return false if name.nil? || name.empty?
        bitmap = Cache.tileset(name) rescue nil
        return false unless bitmap
        i = a3 ? kind - 48 : kind - 80
        col, row = i % 8, i / 8
        # A3 blocks are 64x64; A4 rows alternate 96-high tops and 64-high faces.
        x0 = col * 64
        y0 = a3 ? row * 64 : (row / 2) * 160 + (row.odd? ? 96 : 0)
        hgt = a3 || row.odd? ? 64 : 96
        leafy_pixels?(bitmap, x0, y0, 64, hgt)
      end

      def install_hooks
        return if @installed
        @installed = true
        RGX.register(self)
        if defined?(Spriteset_Map) && Spriteset_Map.method_defined?(:create_viewports)
          Spriteset_Map.prepend(Module.new do
            def create_viewports
              super
              RGX::Lights.viewport = @viewport1
            end

            def update(*args)
              super
              RGX::Lights.update_sprites
            end

            def dispose(*args)
              RGX::Lights.drop_sprites
              super
            end
          end)
        end
        Plane.prepend(Module.new do
          def rgx_collect(items)
            return super unless RGX::Lights.replaces_overlays?
            rule = RGX::Lights.overlay_rule(self)
            return if rule == :drop
            n = items.size
            super
            items[n][0] = rule if rule && items.size > n
          end
        end)
        if defined?(Game_Map) && Game_Map.method_defined?(:setup)
          Game_Map.prepend(Module.new do
            def setup(map_id, *rest)
              super
              RGX::Lights.enter_map(map_id.to_i)
            end
          end)
        end
      end
    end
  end

  # Installs the lighting hooks along with the engine's others, once the
  # game's classes exist.
  singleton_class.prepend(Module.new do
    def install_hooks
      super
    ensure
      RGX::Lights.install_hooks
    end
  end)
end
