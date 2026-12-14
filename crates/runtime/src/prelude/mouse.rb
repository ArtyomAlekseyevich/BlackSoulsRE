# Mouse support for the game's menus and map.
#
# The engine reports the mouse once per frame (`RGX.mouse`: position in the
# game's logical screen pixels, buttons, wheel, whether it moved; nil when the
# player turned the mouse off). Everything the mouse does here goes through
# the game's own code, by briefly answering "yes" to the button the game
# would have read from the keyboard (`RGX::Mouse.inject`), and only inside
# the update of the one window or character it is meant for:
#
# - any open, visible, active Window_Selectable (commands, item and skill
#   lists, choices, the title and shop commands, battle menus, the testing
#   kit): pointing at an item selects it, but only when the mouse actually
#   moved, so it never fights the keyboard; a left click on an item selects
#   it and presses confirm; a right click (or the back button) presses
#   cancel; the wheel moves the cursor like the arrow keys (left / right in
#   one-row windows). The window's own handlers, `cursor_movable?` and
#   overrides decide what happens, exactly as for a key.
# - the save / load screen: point at a slot, click to pick it, wheel to scroll
# - messages: a left click anywhere advances (like confirm), right click like
#   cancel; number input: point at a digit, wheel changes it, click confirms;
#   the shop's quantity: wheel changes it, click confirms
# - the map: a left click walks the player to that tile along a path found
#   over the game's own passability (A* in the engine, `RGX.find_path`). A
#   click on a character or other event walks next to it, turns to it and
#   presses confirm, as if the player had walked up and talked to it; events
#   below the player are walked onto and examined. Walking stops on any key,
#   when something blocks the way, when an event starts, on transfers and
#   while the testing kit is open. A right click opens the menu when the game
#   allows it (the game's own check).
#
# Nothing happens while a window is closed, closing, hidden or inactive.

module RGX
  # Frames shown so far (counted by `debug_tick` in every Graphics.update).
  def self.ticks
    @ticks.to_i
  end

  module Mouse
    LEFT = 1
    RIGHT = 2
    MIDDLE = 4
    BACK = 8
    FORWARD = 16
    CANCEL = RIGHT | BACK

    @x = @y = 0
    @inside = false
    @enabled = false
    @held = @prev = @pressed = @taken = 0
    @wheel = 0
    @moved = false
    @read_at = nil
    @inject = nil

    class << self
      attr_reader :x, :y, :wheel

      # Called from every Input.update. The first call after a new frame
      # reads the engine; later calls in the same frame (the game's windows
      # call Input.update after acting on a key) end this frame's clicks, as
      # they end key triggers.
      def poll
        t = RGX.ticks
        if t == @read_at
          @pressed = 0
          @wheel = 0
          @moved = false
          return
        end
        @read_at = t
        state = RGX.mouse
        unless state
          @enabled = @inside = @moved = false
          @held = @prev = @pressed = @taken = @wheel = 0
          return
        end
        mx, my, @inside, held, @pressed, @wheel, @moved = state
        @enabled = true
        @x = mx.floor
        @y = my.floor
        @prev = @held
        @held = held
        @taken = 0
      end

      def enabled?; @enabled; end
      # Over the game's screen, so position-based actions make sense.
      def usable?; @enabled && @inside; end
      def moved?; @enabled && @moved; end
      def press?(bits); @held & bits != 0; end
      def trigger?(bits); @pressed & ~@taken & bits != 0; end
      def release?(bits); (@prev | @pressed) & ~@held & bits != 0; end

      # Claims this frame's click of `bits`, so nothing else acts on it too.
      def take(bits)
        return false unless trigger?(bits)
        @taken |= @pressed & bits
        true
      end

      def take_wheel
        n = @wheel
        @wheel = 0
        n
      end

      # ---- pretend buttons ---------------------------------------------------

      # Runs the block with Input answering for `buttons` as well:
      # `{ C: :trigger }` makes trigger?, repeat? and press? true,
      # `{ DOWN: :press }` only press? and repeat?. An Input.update inside
      # (a window acting on the button) ends it, as it ends a key press.
      def inject(buttons)
        saved = @inject
        @inject = buttons
        yield
      ensure
        @inject = saved
      end

      def injected?(button, trigger)
        kind = @inject && @inject[button]
        kind && (!trigger || kind == :trigger)
      end

      def input_updated
        @inject = nil
        poll
      end

      # ---- hooks -------------------------------------------------------------

      def hook(name, &body)
        return false unless Object.const_defined?(name)
        Object.const_get(name).prepend(Module.new(&body))
        true
      end

      def install_hooks
        return if @installed
        return unless defined?(Window_Selectable) && defined?(Game_Player)
        @installed = true
        hook(:Window_Selectable) do
          def update
            act = RGX::Mouse::Menus.selectable(self)
            act ? RGX::Mouse.inject(act) { super } : super
          end
        end
        hook(:Window_Message) do
          def update
            act = RGX::Mouse::Menus.message(self)
            act ? RGX::Mouse.inject(act) { super } : super
          end
        end
        hook(:Window_NumberInput) do
          def update
            act = RGX::Mouse::Menus.number_input(self)
            act ? RGX::Mouse.inject(act) { super } : super
          end
        end
        hook(:Window_ShopNumber) do
          def update
            act = RGX::Mouse::Menus.shop_number(self)
            act ? RGX::Mouse.inject(act) { super } : super
          end
        end
        hook(:Scene_File) do
          def update_savefile_selection
            act = RGX::Mouse::Menus.savefiles(self, @savefile_windows || [])
            act ? RGX::Mouse.inject(act) { super } : super
          end

          def rgx_mouse_select(i)
            return if i == @index || !@savefile_windows[i]
            @savefile_windows[@index].selected = false if @savefile_windows[@index]
            @index = i
            @savefile_windows[@index].selected = true
            ensure_cursor_visible
            Sound.play_cursor
          end

          def rgx_mouse_scroll(n)
            target = (@index - n).clamp(0, item_max - 1)
            rgx_mouse_select(target)
          end
        end
        hook(:Scene_Map) do
          def update_call_menu
            act = RGX::Mouse::Walk.menu_click
            act ? RGX::Mouse.inject(act) { super } : super
          end

          def terminate
            RGX::Mouse::Walk.cancel
            super
          end
        end
        hook(:Game_Player) do
          def update
            act = RGX::Mouse::Walk.player_update(self)
            act ? RGX::Mouse.inject(act) { super } : super
          end
        end
        hook(:Game_Map) do
          # While a path is searched the events stand still, so their places
          # are looked up once instead of once per tile edge.
          def events_xy_nt(x, y)
            index = RGX::Mouse::Walk.event_index
            index ? (index[[x, y]] || []) : super
          end
        end
        hook(:Spriteset_Map) do
          def update
            super
            RGX::Mouse::Walk.update_marker(@viewport1)
          end

          def dispose
            RGX::Mouse::Walk.dispose_marker
            super
          end
        end
      end
    end

    # ---- windows ---------------------------------------------------------------

    module Menus
      class << self
        def shown?(w)
          !w.disposed? && w.visible && w.open? && RGX.shown?(w.viewport)
        end

        # The window's place on screen and the part of it inside its viewport:
        # [left, top, clip_x0, clip_y0, clip_x1, clip_y1].
        def frame(w)
          offx, offy, cx, cy, cw, ch = RGX.placement(w.viewport)
          wx = offx + w.x
          wy = offy + w.y
          [wx, wy, [wx, cx].max, [wy, cy].max, [wx + w.width, cx + cw].min, [wy + w.height, cy + ch].min]
        end

        def over?(w)
          _, _, x0, y0, x1, y1 = frame(w)
          Mouse.x >= x0 && Mouse.x < x1 && Mouse.y >= y0 && Mouse.y < y1
        end

        # The mouse in the window's contents coordinates, or nil when it is
        # not over the part of the contents shown inside the padding.
        def contents_point(w)
          wx, wy, x0, y0, x1, y1 = frame(w)
          pad = w.padding
          mx = Mouse.x
          my = Mouse.y
          return nil unless mx >= [wx + pad, x0].max && mx < [wx + w.width - pad, x1].min
          return nil unless my >= [wy + pad, y0].max && my < [wy + w.height - w.padding_bottom, y1].min
          [mx - wx - pad + w.ox, my - wy - pad + w.oy]
        end

        # The item under the mouse among the first `count`, or nil.
        def item_at(w, count)
          lx, ly = contents_point(w)
          return nil unless lx
          [count, 4000].min.times do |i|
            r = w.item_rect(i)
            return i if lx >= r.x && lx < r.x + r.width && ly >= r.y && ly < r.y + r.height
          end
          nil
        end

        def wants_input?
          Mouse.moved? || Mouse.trigger?(LEFT | CANCEL) || Mouse.wheel != 0
        end

        def selectable(w)
          return nil unless Mouse.usable? && w.active && wants_input? && shown?(w)
          # The shop's quantity reads its keys after Window_Selectable#update
          # returns, so it has a hook of its own.
          return nil if defined?(Window_ShopNumber) && w.is_a?(Window_ShopNumber)
          count = w.item_max
          movable = w.cursor_movable?
          whole = w.cursor_all || w.cursor_fix
          hit = if whole then contents_point(w) && w.index
                elsif count > 0 then item_at(w, count)
                end
          hit = nil if hit && hit < 0 && !whole
          if Mouse.moved? && hit && movable && !whole && hit != w.index
            w.select(hit)
            Sound.play_cursor if w.index == hit
          end
          scroll(w) if Mouse.wheel != 0 && movable
          act = nil
          if Mouse.trigger?(LEFT) && (hit || (count == 0 && over?(w)))
            Mouse.take(LEFT)
            w.select(hit) if hit && movable && !whole && hit != w.index
            act = { C: :trigger }
          end
          (act ||= {})[:B] = :trigger if Mouse.take(CANCEL)
          act
        end

        # The wheel moves the cursor a step per notch: down the list, or
        # along a one-row window.
        def scroll(w)
          n = Mouse.take_wheel
          side = w.col_max > 1 && w.horizontal?
          last = w.index
          n.abs.times do
            if side
              n > 0 ? w.cursor_left(false) : w.cursor_right(false)
            else
              n > 0 ? w.cursor_up(false) : w.cursor_down(false)
            end
          end
          Sound.play_cursor if w.index != last
        end

        def shop_number(w)
          return nil unless Mouse.usable? && w.active && wants_input? && shown?(w)
          act = nil
          n = Mouse.take_wheel
          if n != 0 && w.respond_to?(:change_number, true)
            # One per notch, as the right / left keys do.
            last = w.number
            w.send(:change_number, n)
            if w.number != last
              Sound.play_cursor
              w.refresh
            end
          end
          act = { C: :trigger } if over?(w) && Mouse.take(LEFT)
          (act ||= {})[:B] = :trigger if Mouse.take(CANCEL)
          act
        end

        def message(w)
          return nil unless Mouse.usable? && Mouse.trigger?(LEFT | CANCEL) && shown?(w)
          subs = %i[@choice_window @number_window @item_window].map { |iv| w.instance_variable_get(iv) }
          return nil if subs.any? { |s| s && !s.disposed? && s.active }
          return nil unless w.pause || ($game_message && $game_message.has_text?)
          act = nil
          act = { C: :trigger } if Mouse.take(LEFT)
          (act ||= {})[:B] = :trigger if Mouse.take(CANCEL)
          act
        end

        def number_input(w)
          return nil unless Mouse.usable? && w.active && wants_input? && shown?(w)
          digits = w.instance_variable_get(:@digits_max).to_i
          hit = item_at(w, digits)
          if Mouse.moved? && hit && hit != w.instance_variable_get(:@index)
            w.instance_variable_set(:@index, hit)
            Sound.play_cursor
          end
          act = nil
          n = Mouse.take_wheel
          act = { (n > 0 ? :UP : :DOWN) => :press } if n != 0
          if over?(w) && Mouse.take(LEFT)
            w.instance_variable_set(:@index, hit) if hit
            (act ||= {})[:C] = :trigger
          end
          (act ||= {})[:B] = :trigger if Mouse.take(CANCEL)
          act
        end

        def savefiles(scene, windows)
          return nil unless Mouse.usable? && wants_input?
          hit = windows.index { |w| shown?(w) && over?(w) && savefile_inside_view?(w) }
          scene.rgx_mouse_select(hit) if Mouse.moved? && hit
          n = Mouse.take_wheel
          scene.rgx_mouse_scroll(n) if n != 0
          act = nil
          if hit && Mouse.take(LEFT)
            scene.rgx_mouse_select(hit)
            act = { C: :trigger }
          end
          (act ||= {})[:B] = :trigger if Mouse.take(CANCEL)
          act
        end

        # Only the part of a save slot shown in the list's viewport counts.
        def savefile_inside_view?(w)
          _, _, x0, y0, x1, y1 = frame(w)
          x1 > x0 && y1 > y0
        end
      end
    end

    # ---- the map -----------------------------------------------------------------

    module Walk
      # Tiles the path search may look at; a little more than a large map's
      # screenful in every direction.
      LIMIT = 2500
      DIR_BUTTON = { 2 => :DOWN, 4 => :LEFT, 6 => :RIGHT, 8 => :UP }.freeze
      STEP = { 2 => [0, 1], 4 => [-1, 0], 6 => [1, 0], 8 => [0, -1] }.freeze

      class << self
        attr_reader :goal, :event_index

        def cancel
          @goal = nil
          @route = nil
        end

        def walking?; !@goal.nil?; end

        def blocked?
          ($game_map.interpreter.running? rescue true) ||
            ($game_message && $game_message.busy?) ||
            $game_player.transfer? ||
            (defined?(RGX::TestKit) && RGX::TestKit.open?)
        end

        # A key or button the player pressed themselves (outside any
        # pretend presses, which only exist inside the hooked updates).
        def own_input?
          Input.dir4 != 0 || Input.trigger?(:C) || Input.trigger?(:B)
        end

        # The map tile under a screen point, or nil off the map.
        def tile_at(sx, sy)
          pl = $game_player
          px = sx - RGX::Wide.map_pad_x
          py = sy - RGX::Wide.map_pad_y
          left = pl.screen_x - 16 - (pl.real_x - pl.x) * 32
          top = pl.screen_y - 32 + pl.shift_y + pl.jump_height - (pl.real_y - pl.y) * 32
          x = $game_map.round_x(pl.x + ((px - left) / 32.0).floor)
          y = $game_map.round_y(pl.y + ((py - top) / 32.0).floor)
          $game_map.valid?(x, y) ? [x, y] : nil
        end

        def step(x, y, d)
          dx, dy = STEP[d]
          [$game_map.round_x(x + dx), $game_map.round_y(y + dy)]
        end

        def reverse(d); 10 - d; end

        # Events a click on (x, y) is about: ones with something to run on a
        # button press or touch.
        # A character part-way through a step counts on the tile it is drawn
        # over as well as the one it is stepping to.
        def events_at(x, y)
          $game_map.events.values.select do |e|
            next false unless (e.x == x && e.y == y) ||
                              ((e.real_x - x).abs < 0.5 && (e.real_y - y).abs < 0.5)
            !e.instance_variable_get(:@erased) && e.list && e.list.size > 1 && [0, 1, 2].include?(e.trigger)
          end
        end

        # Where to stand for a click on (tx, ty): [[x, y, facing], ...] and
        # what to do there.
        def plan_for(tx, ty)
          evs = events_at(tx, ty)
          solid = evs.find { |e| e.normal_priority? && !e.through }
          return [[[tx, ty, nil]], evs.any? { |e| e.trigger == 0 } ? :here : nil, nil] unless solid
          tx, ty = solid.x, solid.y
          spots = facing_spots(tx, ty)
          [spots, :face, solid]
        end

        # Where the player can stand to face (tx, ty): [[x, y, facing], ...].
        def facing_spots(tx, ty)
          spots = []
          [2, 4, 6, 8].each do |d|
            # Standing one tile away, facing the event; or two away across a
            # counter, which the game also lets the player talk over.
            sx, sy = step(tx, ty, reverse(d))
            spots << [sx, sy, d] if $game_map.valid?(sx, sy)
            if $game_map.valid?(sx, sy) && $game_map.counter?(sx, sy)
              cx, cy = step(sx, sy, reverse(d))
              spots << [cx, cy, d] if $game_map.valid?(cx, cy)
            end
          end
          spots
        end

        def click(sx, sy)
          tile = tile_at(sx, sy)
          return cancel unless tile
          spots, act, event = plan_for(*tile)
          tile = [event.x, event.y] if event
          @goal = { tile: tile, spots: spots, act: act, event: event, map: $game_map.map_id }
          @fails = 0
          @turned = false
          @expect = nil
          route
        end

        # Finds the way from the player to the goal; nil when there is none.
        def route
          pl = $game_player
          index = {}
          $game_map.events.each_value do |e|
            (index[[e.x, e.y]] ||= []) << e if e.pos_nt?(e.x, e.y)
          end
          @event_index = index
          found = RGX.find_path(pl.x, pl.y, @goal[:spots].map { |x, y, _| [x, y] },
                                $game_map.width, $game_map.height,
                                $game_map.loop_horizontal?, $game_map.loop_vertical?, LIMIT,
                                ->(x, y, d) { pl.passable?(x, y, d) })
          @event_index = nil
          return cancel unless found
          reached, dirs = found
          @route = dirs
          # Short of the goal, it walks as near as it can and does nothing there.
          @goal[:act] = nil unless reached
          @goal[:end] = dirs.inject([pl.x, pl.y]) { |(x, y), d| step(x, y, d) }
          @goal
        ensure
          @event_index = nil
        end

        # A click may start or change a walk, also while a step is under way.
        def can_start?
          pl = $game_player
          !blocked? && !pl.vehicle && !pl.instance_variable_get(:@move_route_forcing)
        end

        # The right click on the map opens the menu, through the game's own
        # check for whether it may.
        def menu_click
          return nil unless Mouse.usable? && Mouse.trigger?(CANCEL)
          return nil if blocked?
          Mouse.take(CANCEL)
          cancel
          { B: :trigger }
        end

        # Called before each Game_Player#update; returns the buttons to
        # pretend for it.
        def player_update(pl)
          if Mouse.usable? && Mouse.trigger?(LEFT) && can_start?
            Mouse.take(LEFT)
            click(Mouse.x, Mouse.y)
          end
          return nil unless @goal
          if blocked? || own_input? || @goal[:map] != $game_map.map_id || pl.vehicle
            cancel
            return nil
          end
          return nil if pl.moving? || !pl.movable?
          follow_event(pl)
          return nil unless @goal
          if [pl.x, pl.y] == @goal[:end] || @route.empty?
            return arrive(pl)
          end
          if @expect && [pl.x, pl.y] != @expect
            # The last step did not happen (something stepped in the way):
            # look for another way, a few times.
            @fails += 1
            return cancel if @fails > 3 || !route
          end
          d = @route.first
          return arrive(pl) unless d
          unless pl.passable?(pl.x, pl.y, d)
            @fails += 1
            return cancel if @fails > 3 || !route
            d = @route.first
            return arrive(pl) unless d
          end
          @route.shift
          @expect = step(pl.x, pl.y, d)
          { DIR_BUTTON[d] => :press }
        end

        # A character that walks off is followed: the way is found again to
        # wherever it now stands (a limited number of times).
        def follow_event(pl)
          e = @goal[:event]
          return unless e && [e.x, e.y] != @goal[:tile]
          @goal[:follows] = @goal[:follows].to_i + 1
          return cancel if @goal[:follows] > 20
          @goal[:tile] = [e.x, e.y]
          @goal[:spots] = facing_spots(e.x, e.y)
          @goal[:act] = :face
          @expect = nil
          @turned = false
          route
        end

        def arrive(pl)
          @expect = nil
          spot = @goal[:spots].find { |x, y, _| x == pl.x && y == pl.y }
          act = spot && @goal[:act]
          case act
          when :face
            d = spot[2]
            if pl.direction != d && !@turned
              # Pressing toward the event turns the player to it and starts
              # it if it reacts to touch.
              @turned = true
              return { DIR_BUTTON[d] => :press }
            end
            cancel
            { C: :trigger }
          when :here
            cancel
            { C: :trigger }
          else
            cancel
            nil
          end
        end

        # ---- destination marker ----------------------------------------------

        def update_marker(viewport)
          unless @goal && viewport && !viewport.disposed?
            @marker.visible = false if @marker && !@marker.disposed?
            return
          end
          if @marker.nil? || @marker.disposed? || @marker.viewport != viewport
            dispose_marker
            @marker = Sprite.new(viewport)
            @marker.bitmap = marker_bitmap
            @marker.z = 1
            @marker.blend_type = 1
          end
          tx, ty = @goal[:tile]
          @marker.x = ($game_map.adjust_x(tx) * 32).round
          @marker.y = ($game_map.adjust_y(ty) * 32).round
          @marker.opacity = 120 + (Math.sin(Graphics.frame_count / 6.0) * 60).round
          @marker.visible = true
        end

        def marker_bitmap
          return @marker_bmp if @marker_bmp && !@marker_bmp.disposed?
          b = Bitmap.new(32, 32)
          c = Color.new(255, 255, 255, 200)
          [[2, 2, 8, 2], [2, 2, 2, 8], [22, 2, 8, 2], [28, 2, 2, 8],
           [2, 28, 8, 2], [2, 22, 2, 8], [22, 28, 8, 2], [28, 22, 2, 8]].each do |x, y, w, h|
            b.fill_rect(x, y, w, h, c)
          end
          @marker_bmp = b
        end

        def dispose_marker
          @marker.dispose if @marker && !@marker.disposed?
          @marker = nil
        end
      end
    end
  end

  singleton_class.prepend(Module.new do
    def install_hooks
      super
    ensure
      RGX::Mouse.install_hooks
    end
  end)
end

class << Input
  prepend(Module.new do
    def update
      super
      RGX::Mouse.input_updated
    end

    def press?(button)
      super || RGX::Mouse.injected?(button, false)
    end

    def repeat?(button)
      super || RGX::Mouse.injected?(button, false)
    end

    def trigger?(button)
      super || RGX::Mouse.injected?(button, true)
    end
  end)
end
