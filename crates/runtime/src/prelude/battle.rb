# A new look for the battle screen.
#
# The game's own battle scene keeps doing all the work: its windows, ATB,
# handlers and selection logic are left in place and still take the keys
# and the mouse. This file only changes what is drawn:
#
#   - the party: a HUD along the bottom of the screen instead of the status
#     window, one card per member with a portrait, HP / MP / AP bars that
#     slide to new values (a pale "trail" shows the damage just taken), the
#     numbers counting, a glint on a full AP bar, the acting member lit
#   - commands: a dark panel with a gold edge and a highlight that glides to
#     the selected command, in place of the party and actor command windows
#   - enemies: slim HP and AP bars under each enemy, and when choosing a
#     target, animated brackets and the name around the enemy (also pointed
#     at and clicked with the mouse) instead of the list of names
#   - damage, healing, misses and critical hits pop up as numbers over the
#     battler that took them
#   - the other battle windows (skills, items, help, messages) get a darker
#     frame to match
#
# The game's windows stay where they are, invisible, so their item
# rectangles keep lining up with what is drawn; the panels are drawn at the
# windows' own place each frame.
#
# It is switched on by `battle_ui.toml` at the root of a mod (mods/battle_ui).
# Without that file the battle screen is left exactly as the game draws it.
module RGX
  module BattleUI
    SETTINGS_FILE = "battle_ui.toml"

    GOLD   = [214, 178, 110]
    BONE   = [236, 228, 212]
    INK    = [8, 6, 10]
    DIM    = [150, 140, 128]

    HUD_H = 100  # height of the party HUD, from the bottom of the screen

    class << self
      def color(rgb, alpha = 255)
        Color.new(rgb[0], rgb[1], rgb[2], alpha)
      end

      # Settings from battle_ui.toml: `key = true|false|number|"text"` lines.
      def settings
        return @settings if defined?(@settings)
        raw = RGX.read_file(SETTINGS_FILE)
        @settings = raw && parse(raw.force_encoding(Encoding::UTF_8))
      end

      def parse(text)
        out = {}
        text.each_line do |line|
          line = line.sub(/#.*/, "").strip
          next unless line =~ /\A([A-Za-z_][\w-]*)\s*=\s*(.+)\z/
          key, value = $1, $2.strip
          out[key] = case value
                     when "true" then true
                     when "false" then false
                     when /\A-?\d+\z/ then value.to_i
                     when /\A-?\d*\.\d+\z/ then value.to_f
                     else value.delete('"')
                     end
        end
        out
      end

      def enabled?
        !settings.nil?
      end

      def setting(key, default)
        v = settings && settings[key]
        v.nil? ? default : v
      end

      # The HUD of the battle on screen, if any.
      attr_accessor :hud

      def active?
        !@hud.nil?
      end

      def serif
        @serif ||= Font.exist?("Noto Serif Display") ? ["Noto Serif Display"] + Array(Font.default_name) : Array(Font.default_name)
      end

      def font(size, serif: false, bold: false, rgb: BONE, alpha: 255)
        f = Font.new(serif ? self.serif : Font.default_name, size)
        f.bold = bold
        f.outline = true
        f.shadow = false
        f.out_color = Color.new(0, 0, 0, 200)
        f.color = color(rgb, alpha)
        f
      end

      def ease_out(t)
        t = t.clamp(0.0, 1.0)
        1 - (1 - t)**3
      end

      def popup(battler, kind, value = nil)
        @hud&.popup(battler, kind, value)
      end

      # ---- skins -------------------------------------------------------------

      # A copy of the game's window skin with only its text colours: a window
      # using it draws no frame, back or cursor, and its text colours stay.
      def ghost_skin
        @ghost_skin = nil if @ghost_skin&.disposed?
        @ghost_skin ||= begin
          src = Cache.system("Window")
          skin = Bitmap.new(128, 128)
          skin.blt(64, 96, src, Rect.new(64, 96, 64, 32))
          skin
        end
      end

      # The game's window skin redrawn darker, with a thin gold frame and
      # cursor; its arrows, pause sign and text colours are kept.
      def abyss_skin
        @abyss_skin = nil if @abyss_skin&.disposed?
        @abyss_skin ||= begin
          src = Cache.system("Window")
          s = Bitmap.new(128, 128)
          s.blt(0, 0, src, src.rect)
          s.clear_rect(0, 0, 64, 128)
          s.gradient_fill_rect(0, 0, 64, 64, Color.new(24, 19, 28), Color.new(7, 5, 9), true)
          # The frame: an outer 16-pixel ring around the arrows in the middle.
          [[64, 0, 64, 16], [64, 48, 64, 16], [64, 16, 16, 32], [112, 16, 16, 32]].each { |r| s.clear_rect(*r) }
          gold = color(GOLD, 170)
          dark = Color.new(0, 0, 0, 170)
          s.fill_rect(64, 0, 64, 1, dark)
          s.fill_rect(64, 63, 64, 1, dark)
          s.fill_rect(64, 0, 1, 64, dark)
          s.fill_rect(127, 0, 1, 64, dark)
          s.fill_rect(66, 2, 60, 1, gold)
          s.fill_rect(66, 61, 60, 1, gold)
          s.fill_rect(66, 2, 1, 60, gold)
          s.fill_rect(125, 2, 1, 60, gold)
          [[66, 2], [125, 2], [66, 61], [125, 61]].each do |x, y|
            s.fill_rect(x - 1, y - 1, 3, 3, color(GOLD, 230))
          end
          # The cursor.
          s.clear_rect(64, 64, 32, 32)
          s.gradient_fill_rect(65, 65, 30, 30, color(GOLD, 70), color(GOLD, 20))
          s.fill_rect(64, 64, 32, 1, color(GOLD, 200))
          s.fill_rect(64, 95, 32, 1, color(GOLD, 200))
          s.fill_rect(64, 64, 1, 32, color(GOLD, 120))
          s.fill_rect(95, 64, 1, 32, color(GOLD, 40))
          s
        end
      end

      # ---- hooks -------------------------------------------------------------

      def hook(name, method, &body)
        return false unless Object.const_defined?(name)
        klass = Object.const_get(name)
        return false unless klass.method_defined?(method) || klass.private_method_defined?(method)
        klass.prepend(Module.new(&body))
        true
      end

      def install_hooks
        return if @installed
        @installed = true
        return unless enabled? && defined?(Scene_Battle) && defined?(Spriteset_Battle)

        hook(:Scene_Battle, :create_all_windows) do
          def create_all_windows
            super
            RGX::BattleUI.hud&.dispose
            RGX::BattleUI.hud = RGX::BattleUI::Hud.new(self)
          end

          def update_basic
            super
            RGX::BattleUI.hud&.update
          end

          def terminate
            super
            RGX::BattleUI.hud&.dispose
            RGX::BattleUI.hud = nil
          end
        end

        hook(:Window_BattleLog, :display_damage) do
          def display_damage(target, item)
            RGX::BattleUI::Hud.report(target)
            super
          end
        end

        # The game's own enemy gauges and HP bars give way to the HUD's.
        hook(:Sprite_Enemy_Gauge, :update_rect) do
          def update_rect(*args)
            super
            self.visible = false if RGX::BattleUI.active?
          end
        end
        hook(:Sprite_EnemyStatus, :update) do
          def update
            super
            self.visible = !RGX::BattleUI.active?
          end
        end

        # Pointing at an enemy or a party card picks it as the target.
        hook(:Window_BattleEnemy, :update) do
          def update
            act = RGX::BattleUI.hud&.pointer_act(self, :enemy)
            act ? RGX::Mouse.inject(act) { super } : super
          end
        end
        hook(:Window_BattleActor, :update) do
          def update
            act = RGX::BattleUI.hud&.pointer_act(self, :actor)
            act ? RGX::Mouse.inject(act) { super } : super
          end
        end
      end
    end

    # A horizontal bar: a frame, a pale trail that lags behind changes and
    # the coloured fill, each a sprite cut to length with src_rect.
    class Bar
      attr_reader :x, :y, :width, :height

      def initialize(viewport, width, height, c1, c2, trail: [250, 214, 176], glint: false)
        @width, @height = width, height
        @back = Sprite.new(viewport)
        @back.bitmap = Bitmap.new(width + 2, height + 2)
        @back.bitmap.fill_rect(0, 0, width + 2, height + 2, Color.new(0, 0, 0, 210))
        @back.bitmap.gradient_fill_rect(1, 1, width, height, Color.new(30, 24, 34, 230), Color.new(14, 11, 16, 230), true)
        @trail = Sprite.new(viewport)
        @trail.bitmap = Bitmap.new(width, height)
        @trail.bitmap.fill_rect(0, 0, width, height, BattleUI.color(trail, 230))
        @fill = Sprite.new(viewport)
        @fill.bitmap = Bitmap.new(width, height)
        @fill.bitmap.gradient_fill_rect(0, 0, width, height, BattleUI.color(c1), BattleUI.color(c2))
        # A lighter top edge and darker bottom give the fill some depth.
        # (fill_rect replaces pixels, so the edges are drawn in solid tints.)
        lit = ->(c, k) { c.map { |v| (v + (255 - v) * k).round } }
        shade = ->(c, k) { c.map { |v| (v * (1 - k)).round } }
        @fill.bitmap.gradient_fill_rect(0, 0, width, 1, BattleUI.color(lit.(c1, 0.45)), BattleUI.color(lit.(c2, 0.45)))
        if height > 3
          @fill.bitmap.gradient_fill_rect(0, height - 1, width, 1, BattleUI.color(shade.(c1, 0.35)), BattleUI.color(shade.(c2, 0.35)))
        end
        if glint
          @glint = Sprite.new(viewport)
          @glint.bitmap = Bitmap.new(24, height)
          @glint.bitmap.gradient_fill_rect(0, 0, 12, height, Color.new(255, 255, 255, 0), Color.new(255, 255, 255, 190))
          @glint.bitmap.gradient_fill_rect(12, 0, 12, height, Color.new(255, 255, 255, 190), Color.new(255, 255, 255, 0))
          @glint.blend_type = 1
        end
        @shown = nil
        @lag = nil
        @hold = 0
        @t = 0
        sprites.each { |s| s.src_rect = Rect.new(0, 0, s.bitmap.width, s.bitmap.height) }
      end

      def sprites
        [@back, @trail, @fill, @glint].compact
      end

      def place(x, y, z)
        @x, @y = x, y
        @back.x, @back.y, @back.z = x - 1, y - 1, z
        @trail.x, @trail.y, @trail.z = x, y, z + 1
        @fill.x, @fill.y, @fill.z = x, y, z + 2
        if @glint
          @glint.y, @glint.z = y, z + 3
        end
      end

      def opacity=(v)
        sprites.each { |s| s.opacity = v }
      end

      def visible=(v)
        sprites.each { |s| s.visible = v }
      end

      def flash(rgb, frames)
        @fill.flash(BattleUI.color(rgb, 200), frames)
      end

      # Moves toward `rate` (0..1). Losses leave the trail behind for a
      # moment; gains run the trail ahead and the fill catches up.
      def update(rate, ready: false)
        rate = rate.to_f
        rate = 0.0 if rate.nan? || rate < 0
        rate = 1.0 if rate > 1
        @t += 1
        if @shown.nil?
          @shown = @lag = rate
        elsif rate < @shown - 0.0005
          @hold = 28 if @lag <= @shown + 0.0005 || @gain
          @lag = @shown if @gain
          @gain = false
          @shown = rate
        elsif rate > @shown + 0.0005
          @gain = true if @lag <= @shown + 0.0005
          @lag = rate if @lag < rate
          @shown += [(rate - @shown) * 0.12, 0.004].max
          @shown = rate if @shown > rate
        end
        if @lag > @shown
          if @hold > 0
            @hold -= 1
          elsif rate <= @shown
            @lag -= [(@lag - @shown) * 0.08, 0.003].max
            @lag = @shown if @lag < @shown
          end
        else
          @lag = @shown
          @gain = false
        end
        # A gain's trail runs ahead in green.
        @trail.color = @gain ? Color.new(110, 255, 140, 200) : Color.new(0, 0, 0, 0)
        @fill.src_rect.width = (@width * @shown).round
        @trail.src_rect.width = (@width * @lag).round
        @fill.update
        return unless @glint
        @glint.visible &&= ready
        if ready
          sweep = (@t * 3) % (@width + 90) - 24
          @glint.x = @x + sweep
          left = [@x - @glint.x, 0].max
          right = [@glint.x + 24 - (@x + @width), 0].max
          @glint.src_rect.set(left, 0, [24 - left - right, 0].max, @height)
          @glint.x += left
        end
      end

      def rate
        @shown || 0
      end

      def dispose
        sprites.each do |s|
          s.bitmap.dispose
          s.dispose
        end
      end
    end

    # One party member's card in the HUD.
    class Card
      PORTRAIT = 72
      attr_reader :actor, :x, :y, :width

      def initialize(viewport, actor, x, y, width)
        @actor = actor
        @x, @y, @width = x, y, width
        @t = rand(1000)
        @frame = Sprite.new(viewport)
        @frame.z = 10
        @portrait = Sprite.new(viewport)
        @portrait.z = 11
        @glow = Sprite.new(viewport)
        @glow.z = 9
        @glow.blend_type = 1
        @text = Sprite.new(viewport)
        @text.z = 30
        @select = Sprite.new(viewport)
        @select.z = 40
        @select.blend_type = 1
        bar_x = PORTRAIT + 14
        bar_w = width - bar_x
        small = ((bar_w - 14) * 0.56).floor
        @layout = { bar_x: bar_x, bar_w: bar_w, mp_w: small, ap_x: bar_x + small + 14, ap_w: bar_w - small - 14 }
        @hp = Bar.new(viewport, bar_w, 9, [150, 22, 34], [232, 72, 64])
        @mp = Bar.new(viewport, small, 5, [36, 64, 160], [96, 160, 246], trail: [210, 230, 255])
        @ap = Bar.new(viewport, @layout[:ap_w], 5, [86, 46, 160], [186, 128, 255], trail: [235, 220, 255], glint: true)
        @shown = {}
        @shake = 0
        draw_frame
        draw_portrait
        place(0, 0)
      end

      def bars
        [@hp, @mp, @ap]
      end

      def sprites
        [@frame, @portrait, @glow, @text, @select]
      end

      def place(dx, dy)
        sx = @x + dx
        sy = @y + dy
        [@frame, @portrait, @text, @select].each { |s| s.x, s.y = sx, sy }
        @glow.x, @glow.y = sx - 14, sy - 14
        l = @layout
        @hp.place(sx + l[:bar_x], sy + 44, 20)
        @mp.place(sx + l[:bar_x], sy + 72, 20)
        @ap.place(sx + l[:ap_x], sy + 72, 20)
      end

      def draw_frame
        b = Bitmap.new(@width, HUD_H)
        p = PORTRAIT
        gold = BattleUI.color(GOLD, 210)
        b.fill_rect(0, 4, p + 4, p + 4, Color.new(0, 0, 0, 220))
        b.fill_rect(1, 5, p + 2, 1, gold)
        b.fill_rect(1, p + 6, p + 2, 1, gold)
        b.fill_rect(1, 5, 1, p + 2, gold)
        b.fill_rect(p + 2, 5, 1, p + 2, gold)
        [[1, 5], [p + 2, 5], [1, p + 6], [p + 2, p + 6]].each do |cx, cy|
          b.fill_rect(cx - 1, cy, 3, 1, BattleUI.color(GOLD))
          b.fill_rect(cx, cy - 1, 1, 3, BattleUI.color(GOLD))
        end
        # A hairline under the name, fading to the right.
        lx = @layout[:bar_x]
        b.gradient_fill_rect(lx, 27, @layout[:bar_w], 1, BattleUI.color(GOLD, 150), BattleUI.color(GOLD, 0))
        @frame.bitmap = b

        g = Bitmap.new(p + 32, p + 32)
        steps = 8
        steps.times do |i|
          inset = i * 2
          g.fill_rect(inset, inset, g.width - inset * 2, g.height - inset * 2, BattleUI.color(GOLD, 10 + i * 4))
        end
        @glow.bitmap = g
        @glow.opacity = 0

        s = Bitmap.new(@width + 8, HUD_H)
        s.fill_rect(0, 0, s.width, 1, BattleUI.color(GOLD, 200))
        s.fill_rect(0, HUD_H - 4, s.width, 1, BattleUI.color(GOLD, 200))
        s.gradient_fill_rect(0, 1, s.width, 14, BattleUI.color(GOLD, 60), BattleUI.color(GOLD, 0), true)
        @select.bitmap = s
        @select.ox = 4
        @select.oy = 2
        @select.visible = false
      end

      def draw_portrait
        b = Bitmap.new(PORTRAIT, PORTRAIT)
        b.gradient_fill_rect(b.rect, Color.new(46, 36, 44), Color.new(12, 9, 13), true)
        name = @actor.face_name.to_s
        if !name.empty?
          face = Cache.face(name)
          i = @actor.face_index
          b.stretch_blt(b.rect, face, Rect.new(i % 4 * 96, i / 4 * 96, 96, 96))
        elsif !@actor.character_name.to_s.empty?
          draw_character(b)
        end
        @portrait.bitmap = b
        @portrait.ox = -3
        @portrait.oy = -6
        @face_key = [@actor.face_name, @actor.face_index]
      end

      # Without a face, the member's walking sprite (facing the viewer),
      # enlarged on a dark ground with a soft light behind it.
      def draw_character(b)
        sheet = Cache.character(@actor.character_name)
        sign = @actor.character_name[/\A[!$]./]
        single = sign && sign.include?("$")
        cw = single ? sheet.width / 3 : sheet.width / 12
        ch = single ? sheet.height / 4 : sheet.height / 8
        n = single ? 0 : @actor.character_index
        src = Rect.new((n % 4 * 3 + 1) * cw, (n / 4 * 4) * ch, cw, ch)
        4.times do |i|
          r = 34 - i * 7
          b.fill_rect(PORTRAIT / 2 - r, PORTRAIT / 2 - r + 6, r * 2, r * 2, Color.new(70 + i * 12, 54 + i * 10, 60 + i * 8))
        end
        scale = [(PORTRAIT - 8).to_f / ch, (PORTRAIT - 8).to_f / cw].min
        dw = (cw * scale).round
        dh = (ch * scale).round
        b.stretch_blt(Rect.new((PORTRAIT - dw) / 2, PORTRAIT - dh - 2, dw, dh), sheet, src)
      end

      def hit?(mx, my)
        mx >= @x && mx < @x + @width && my >= @y && my < @y + HUD_H - 8
      end

      # Where popups over this member start.
      def popup_point
        [@x + PORTRAIT + 14 + @layout[:bar_w] / 2, @y + 6]
      end

      def hurt
        @shake = 12
        @portrait.flash(Color.new(255, 40, 40, 200), 18)
      end

      def update(opacity, acting, selected)
        @t += 1
        draw_portrait if @face_key != [@actor.face_name, @actor.face_index]
        dx = 0
        if @shake > 0
          @shake -= 1
          dx = (@shake.odd? ? 1 : -1) * (@shake / 3 + 1)
        end
        lift = acting ? -3 : 0
        place(dx, lift)

        dead = @actor.dead?
        ap_rate = @actor.respond_to?(:ap_rate) ? @actor.ap_rate : 0
        ready = acting || ap_rate >= 1.0
        @hp.update(@actor.mhp > 0 ? @actor.hp.to_f / @actor.mhp : 0)
        @mp.update(@actor.mmp > 0 ? @actor.mp.to_f / @actor.mmp : 0)
        @ap.update(ap_rate, ready: ready && !dead)
        low = !dead && @actor.mhp > 0 && @actor.hp * 4 < @actor.mhp
        if low && @t % 50 == 0
          @hp.flash([255, 90, 90], 30)
        end

        sprites.each { |s| s.opacity = opacity }
        bars.each { |b| b.opacity = opacity }
        @portrait.tone = dead ? Tone.new(-40, -40, -40, 255) : (low ? Tone.new(40, -20, -20, 0) : Tone.new(0, 0, 0, 0))
        @glow.opacity = acting ? (opacity * (0.55 + 0.25 * Math.sin(@t / 9.0))).to_i : 0
        @select.visible = selected
        @select.opacity = (opacity * (0.7 + 0.3 * Math.sin(@t / 5.0))).to_i if selected
        @portrait.update
        refresh_text(ready, dead, acting)
      end

      def count(key, target)
        cur = @shown[key]
        return @shown[key] = target if cur.nil?
        diff = target - cur
        return cur if diff == 0
        step = (diff.abs / 6.0).ceil
        @shown[key] = cur + (diff > 0 ? step : -step)
      end

      def refresh_text(ready, dead, acting)
        hp = count(:hp, @actor.hp)
        mp = count(:mp, @actor.mp)
        ap = @actor.respond_to?(:ap_rate_100) ? @actor.ap_rate_100 : nil
        pulse = ready && !dead ? (@t / 6) % 8 : 0
        key = [hp, mp, ap, @actor.mhp, @actor.mmp, @actor.name, @actor.state_icons + @actor.buff_icons, ready, dead, acting, pulse]
        return if key == @text_key
        @text_key = key
        b = (@text.bitmap ||= Bitmap.new(@width, HUD_H))
        b.clear
        l = @layout
        bx = l[:bar_x]
        b.font = BattleUI.font(22, rgb: acting ? [255, 236, 190] : BONE)
        name_w = [b.text_size(@actor.name).width + 4, l[:bar_w]].min
        b.draw_text(bx, 2, name_w, 26, @actor.name)
        icons = @actor.state_icons + @actor.buff_icons
        ix = bx + name_w + 6
        icons.each do |icon|
          break if ix + 20 > @width
          draw_icon(b, icon, ix, 6)
          ix += 20
        end
        # HP
        b.font = BattleUI.font(14, serif: true, bold: true, rgb: GOLD)
        b.draw_text(bx, 26, 40, 18, "HP")
        max_text = " / #{@actor.mhp}"
        b.font = BattleUI.font(13, serif: true, rgb: DIM)
        small_w = b.text_size(max_text).width
        b.draw_text(bx, 26, l[:bar_w], 18, max_text, 2)
        b.font = BattleUI.font(17, serif: true, rgb: dead ? [220, 80, 70] : BONE)
        b.draw_text(bx, 25, l[:bar_w] - small_w, 20, hp.to_s, 2)
        # MP
        b.font = BattleUI.font(13, serif: true, bold: true, rgb: [140, 180, 255])
        b.draw_text(bx, 56, 30, 16, "MP")
        b.font = BattleUI.font(13, serif: true)
        b.draw_text(bx, 56, l[:mp_w], 16, mp.to_s, 2)
        # AP
        if ap
          b.font = BattleUI.font(13, serif: true, bold: true, rgb: [196, 160, 255])
          b.draw_text(l[:ap_x], 56, 30, 16, "AP")
          if ready && !dead
            glow = 200 + (Math.sin(pulse * Math::PI / 4) * 55).to_i
            b.font = BattleUI.font(12, serif: true, bold: true, rgb: [255, 222, 150], alpha: glow)
            b.draw_text(l[:ap_x], 57, l[:ap_w], 15, "READY", 2)
          else
            b.font = BattleUI.font(13, serif: true)
            b.draw_text(l[:ap_x], 56, l[:ap_w], 16, "#{ap}%", 2)
          end
        end
      end

      def draw_icon(b, index, x, y)
        sheet = Cache.system("Iconset")
        b.stretch_blt(Rect.new(x, y, 18, 18), sheet, Rect.new(index % 16 * 24, index / 16 * 24, 24, 24))
      end

      def dispose
        sprites.each do |s|
          s.bitmap&.dispose
          s.dispose
        end
        bars.each(&:dispose)
      end
    end

    # The panel drawn in place of a command window.
    class CommandPanel
      def initialize(viewport, window)
        @window = window
        @back = Sprite.new(viewport)
        @back.z = 50
        @text = Sprite.new(viewport)
        @text.z = 52
        @hot = Sprite.new(viewport)
        @hot.z = 53
        @bar = Sprite.new(viewport)
        @bar.z = 51
        @gem = Sprite.new(viewport)
        @gem.z = 54
        @gem.bitmap = gem_bitmap
        @gem.ox = 4
        @gem.oy = 4
        @t = 0
        @cursor_y = nil
      end

      def sprites
        [@back, @text, @hot, @bar, @gem]
      end

      def gem_bitmap
        b = Bitmap.new(9, 9)
        gold = BattleUI.color([255, 226, 160])
        [[4, 0, 1, 9], [3, 1, 3, 7], [2, 2, 5, 5], [1, 3, 7, 3], [0, 4, 9, 1]].each { |r| b.fill_rect(*r, gold) }
        b.fill_rect(4, 2, 1, 2, Color.new(255, 255, 255))
        b
      end

      def key
        w = @window
        items = (0...w.item_max).map { |i| [w.command_name(i), w.command_enabled?(i)] }
        [w.width, w.height, items, w.oy]
      end

      def rebuild
        w = @window
        @key = key
        [@back, @text, @hot, @bar].each { |s| s.bitmap&.dispose }
        width, height = w.width, w.height
        b = Bitmap.new(width, height)
        b.gradient_fill_rect(0, 0, width, height, Color.new(*INK, 245), Color.new(*INK, 200))
        b.gradient_fill_rect(0, 0, 3, height / 2, BattleUI.color(GOLD, 40), BattleUI.color(GOLD, 255), true)
        b.gradient_fill_rect(0, height / 2, 3, height - height / 2, BattleUI.color(GOLD, 255), BattleUI.color(GOLD, 40), true)
        b.gradient_fill_rect(3, 0, width - 3, 1, BattleUI.color(GOLD, 200), BattleUI.color(GOLD, 0))
        b.gradient_fill_rect(3, height - 1, width - 3, 1, BattleUI.color(GOLD, 200), BattleUI.color(GOLD, 0))
        @back.bitmap = b

        t = Bitmap.new(width, height)
        h = Bitmap.new(width, height)
        pad = w.padding
        w.item_max.times do |i|
          r = w.item_rect_for_text(i)
          x = pad + r.x + 10
          y = pad + r.y - w.oy
          next if y + r.height < 0 || y > height
          name = w.command_name(i)
          name = name.first if name.is_a?(Array)  # [name, icon] in some command scripts
          name = name.to_s
          enabled = w.command_enabled?(i)
          t.font = BattleUI.font(w.contents.font.size, rgb: enabled ? [200, 190, 176] : [110, 102, 96], alpha: enabled ? 255 : 170)
          t.draw_text(x, y, r.width - 10, r.height, name, w.respond_to?(:alignment) ? w.alignment : 0)
          h.font = BattleUI.font(w.contents.font.size, rgb: enabled ? [255, 240, 205] : [150, 140, 130])
          h.font.out_color = Color.new(60, 30, 0, 230)
          h.draw_text(x + 3, y, r.width - 10, r.height, name, w.respond_to?(:alignment) ? w.alignment : 0)
        end
        @text.bitmap = t
        @hot.bitmap = h
        @hot.src_rect = Rect.new(0, 0, width, 0)

        ih = w.respond_to?(:item_height) ? w.item_height : 24
        bar = Bitmap.new(width - 4, ih + 2)
        bar.gradient_fill_rect(0, 0, bar.width, bar.height, Color.new(120, 84, 36, 230), Color.new(60, 40, 20, 0))
        bar.gradient_fill_rect(0, 0, bar.width, 1, BattleUI.color([255, 230, 170], 200), BattleUI.color(GOLD, 0))
        bar.gradient_fill_rect(0, bar.height - 1, bar.width, 1, BattleUI.color([255, 230, 170], 160), BattleUI.color(GOLD, 0))
        @bar.bitmap = bar
      end

      def update
        w = @window
        if w.disposed? || !w.visible || w.openness <= 0 || w.item_max <= 0
          sprites.each { |s| s.visible = false }
          return
        end
        rebuild if @key != key
        @t += 1
        offx, offy = RGX.placement(w.viewport)
        open = w.openness / 255.0
        slide = ((1 - BattleUI.ease_out(open)) * -24).round
        x = offx + w.x + slide
        y = offy + w.y
        alpha = (255 * open * (w.active ? 1.0 : 0.85)).to_i
        sprites.each do |s|
          s.visible = true
          s.x, s.y = x, y
          s.opacity = alpha
        end
        if w.index >= 0
          r = w.item_rect(w.index)
          target = w.padding + r.y - w.oy
          @cursor_y = target if @cursor_y.nil? || !w.active && (@cursor_y - target).abs > 40
          @cursor_y += (target - @cursor_y) * 0.35
          @cursor_y = target if (target - @cursor_y).abs < 0.5
          cy = @cursor_y.round
          @bar.y = y + cy - 1
          @bar.x = x + 2
          @bar.opacity = (alpha * (0.85 + 0.15 * Math.sin(@t / 10.0))).to_i
          @hot.src_rect.set(0, cy, w.width, r.height)
          @hot.y = y + cy
          @gem.x = x + w.padding + 2 + (Math.sin(@t / 7.0) * 1.5).round
          @gem.y = y + cy + r.height / 2
          @gem.visible = w.active
        else
          @bar.visible = @hot.visible = @gem.visible = false
          @cursor_y = nil
        end
      end

      def dispose
        sprites.each do |s|
          s.bitmap&.dispose
          s.dispose
        end
      end
    end

    # Bars and target brackets for one enemy.
    class EnemyPlate
      W = 84

      attr_reader :sprite

      def initialize(viewport, sprite)
        @sprite = sprite
        @enemy = sprite.battler
        @hp = Bar.new(viewport, W, 4, [140, 24, 30], [226, 80, 62])
        @ap = Bar.new(viewport, W, 2, [86, 46, 160], [196, 140, 255], trail: [235, 220, 255], glint: true)
        @icons = Sprite.new(viewport)
        @icons.z = 25
        @name = Sprite.new(viewport)
        @name.z = 60
        @corners = 4.times.map do |i|
          s = Sprite.new(viewport)
          s.bitmap = corner_bitmap
          s.src_rect = Rect.new((i % 2) * 14, (i / 2) * 14, 14, 14)
          s.z = 58
          s
        end
        @t = 0
        @focus = 0
        @recent = 0
        @last_hp = @enemy.hp
      end

      def corner_bitmap
        @@corners = nil if defined?(@@corners) && @@corners&.disposed?
        @@corners ||= begin
          b = Bitmap.new(28, 28)
          dark = Color.new(0, 0, 0, 200)
          gold = BattleUI.color([255, 214, 140])
          # top-left, top-right, bottom-left, bottom-right, each 14x14
          [[0, 0, 1, 1], [14, 0, -1, 1], [0, 14, 1, -1], [14, 14, -1, -1]].each do |ox, oy, sx, sy|
            bx = sx > 0 ? ox : ox + 13
            by = sy > 0 ? oy : oy + 13
            b.fill_rect([bx, bx + sx * 11].min, [by, by + sy * 3].min, 12, 4, dark)
            b.fill_rect([bx, bx + sx * 3].min, [by, by + sy * 11].min, 4, 12, dark)
            b.fill_rect([bx + sx, bx + sx * 10].min, [by + sy, by + sy * 2].min, 10, 2, gold)
            b.fill_rect([bx + sx, bx + sx * 2].min, [by + sy, by + sy * 10].min, 2, 10, gold)
          end
          b
        end
      end

      def bars
        [@hp, @ap]
      end

      def sprites
        [@icons, @name] + @corners
      end

      # The enemy sprite's box on screen.
      def box
        s = @sprite
        w = s.src_rect.width * s.zoom_x
        h = s.src_rect.height * s.zoom_y
        offx, offy = RGX.placement(s.viewport)
        left = offx + s.x - s.ox * s.zoom_x
        top = offy + s.y - s.oy * s.zoom_y
        [left, top, w, h]
      end

      def hit?(mx, my)
        return false unless shown?
        l, t, w, h = box
        mx >= l && mx < l + w && my >= t && my < t + h
      end

      def shown?
        !@sprite.disposed? && @sprite.bitmap && @enemy.exist? && @enemy.alive? && @sprite.opacity > 0 && @sprite.visible
      end

      def center
        l, t, w, h = box
        [l + w / 2, t + h * 0.45]
      end

      def update(opacity, focused, hud_top)
        @t += 1
        alive = shown?
        @recent = 90 if @enemy.hp != @last_hp
        @last_hp = @enemy.hp
        @recent -= 1 if @recent > 0
        @focus = focused ? [@focus + 0.15, 1.0].min : [@focus - 0.15, 0.0].max
        unless alive || @hp.rate > 0.001 && @sprite.opacity > 0
          bars.each { |b| b.visible = false }
          sprites.each { |s| s.visible = false }
          return
        end
        l, t, w, h = box
        cx = (l + w / 2).round
        base = [t + h + 6, hud_top - 30].min.round
        hide_hp = defined?(Saba::SesSys) && @enemy.enemy.note.include?("<HIDE_HP>")
        fade = (opacity * [@sprite.opacity / 255.0, 1.0].min).to_i
        @hp.visible = !hide_hp
        @hp.place(cx - W / 2, base, 20)
        @hp.opacity = fade
        @hp.update(@enemy.mhp > 0 ? @enemy.hp.to_f / @enemy.mhp : 0)
        show_ap = @enemy.respond_to?(:ap_rate) && (!@enemy.respond_to?(:draw_gauge?) || @enemy.draw_gauge?(3))
        @ap.visible = show_ap && alive
        @ap.place(cx - W / 2, base + 7, 20)
        @ap.opacity = fade
        @ap.update(show_ap ? @enemy.ap_rate : 0, ready: show_ap && @enemy.ap_rate >= 1.0)

        draw_icons
        @icons.visible = alive
        @icons.x = cx - W / 2
        @icons.y = base - 18
        @icons.opacity = fade

        draw_name
        name_alpha = [@focus, @recent > 0 ? [@recent / 30.0, 1.0].min * 0.8 : 0].max
        @name.visible = alive && name_alpha > 0
        @name.x = cx
        @name.y = focused ? [t - 26, 2].max.round : base + 12
        @name.opacity = (fade * name_alpha).to_i

        show = alive && @focus > 0
        pulse = (Math.sin(@t / 6.0) * 3).round
        inset = (-6 - pulse + (1 - BattleUI.ease_out(@focus)) * 18).round
        pos = [[l - inset, t - inset], [l + w + inset - 14, t - inset],
               [l - inset, t + h + inset - 14], [l + w + inset - 14, t + h + inset - 14]]
        @corners.each_with_index do |s, i|
          s.visible = show
          s.x, s.y = pos[i][0].round, pos[i][1].round
          s.opacity = (fade * @focus).to_i
        end
      end

      def draw_icons
        icons = @enemy.states.reject { |st| st.respond_to?(:saba_invisible?) && st.saba_invisible? }
                      .map(&:icon_index).reject(&:zero?) + @enemy.buff_icons
        return if icons == @icon_key
        @icon_key = icons
        b = (@icons.bitmap ||= Bitmap.new(W, 16))
        b.clear
        sheet = Cache.system("Iconset")
        icons.first(W / 16).each_with_index do |icon, i|
          b.stretch_blt(Rect.new(i * 16, 0, 16, 16), sheet, Rect.new(icon % 16 * 24, icon / 16 * 24, 24, 24))
        end
      end

      def draw_name
        name = @enemy.name
        return if name == @name_key
        @name_key = name
        @name.bitmap&.dispose
        f = BattleUI.font(17, serif: true, rgb: [255, 230, 180])
        tmp = Bitmap.new(8, 8)
        tmp.font = f
        tw = tmp.text_size(name).width + 24
        tmp.dispose
        b = Bitmap.new(tw, 22)
        b.gradient_fill_rect(0, 4, tw / 2, 16, Color.new(*INK, 0), Color.new(*INK, 190))
        b.gradient_fill_rect(tw / 2, 4, tw - tw / 2, 16, Color.new(*INK, 190), Color.new(*INK, 0))
        b.gradient_fill_rect(0, 20, tw / 2, 1, BattleUI.color(GOLD, 0), BattleUI.color(GOLD, 200))
        b.gradient_fill_rect(tw / 2, 20, tw - tw / 2, 1, BattleUI.color(GOLD, 200), BattleUI.color(GOLD, 0))
        b.font = f
        b.draw_text(0, 0, tw, 22, name, 1)
        @name.bitmap = b
        @name.ox = tw / 2
      end

      def dispose
        bars.each(&:dispose)
        @icons.bitmap&.dispose
        @name.bitmap&.dispose
        sprites.each(&:dispose)
      end
    end

    # A number or word rising from a battler.
    class Popup
      LIFE = 64

      def initialize(viewport, x, y, kind, value, stack)
        @sprite = Sprite.new(viewport)
        @sprite.z = 100 + stack
        @x = x + rand(-6..6)
        @y = y - stack * 22
        @kind = kind
        @t = 0
        draw(kind, value)
        update
      end

      def draw(kind, value)
        text, rgb, size, label = case kind
                                 when :critical then [value.to_s, [255, 206, 90], 38, "CRITICAL"]
                                 when :heal then ["+#{value}", [136, 255, 170], 30, nil]
                                 when :mp then [value.to_s, [130, 186, 255], 24, "MP"]
                                 when :mp_heal then ["+#{value}", [130, 186, 255], 24, "MP"]
                                 when :miss then ["MISS", [190, 184, 176], 22, nil]
                                 when :evade then ["EVADED", [190, 184, 176], 22, nil]
                                 else [value.to_s, [255, 244, 232], 30, nil]
                                 end
        b = Bitmap.new(220, 64)
        if label
          b.font = BattleUI.font(12, serif: true, bold: true, rgb: rgb)
          b.font.out_color = Color.new(40, 10, 0, 230)
          b.draw_text(0, 0, 220, 16, label, 1)
        end
        b.font = BattleUI.font(size, serif: true, bold: true, rgb: rgb)
        b.font.out_color = kind == :critical ? Color.new(110, 20, 0, 255) : Color.new(0, 0, 0, 230)
        b.draw_text(0, 10, 220, 50, text, 1)
        @sprite.bitmap = b
        @sprite.ox = 110
        @sprite.oy = 36
      end

      def done?
        @t > LIFE
      end

      def update
        @t += 1
        pop = @t < 8 ? @t / 8.0 : 1.0
        big = @kind == :critical ? 2.2 : 1.7
        zoom = big - (big - 1.0) * BattleUI.ease_out(pop)
        @sprite.zoom_x = @sprite.zoom_y = zoom
        rise = BattleUI.ease_out(@t / 50.0) * 26
        shake = @kind == :critical && @t < 14 ? rand(-2..2) : 0
        @sprite.x = @x + shake
        @sprite.y = @y - rise
        fade_in = [@t / 4.0, 1.0].min
        fade_out = @t > 44 ? 1 - (@t - 44) / 20.0 : 1.0
        @sprite.opacity = (255 * fade_in * fade_out).clamp(0, 255).to_i
      end

      def dispose
        @sprite.bitmap.dispose
        @sprite.dispose
      end
    end

    # Everything drawn over one battle.
    class Hud
      GHOSTS = %i[@status_window @party_command_window @actor_command_window @enemy_window @actor_window].freeze
      PLAIN = %i[@log_window @scroll_text_window].freeze

      # Called as the log shows a battler's damage: queues its popup.
      def self.report(target)
        hud = BattleUI.hud
        return unless hud && BattleUI.setting("damage_numbers", true)
        r = target.result
        if r.missed
          hud.popup(target, :miss)
        elsif r.evaded
          hud.popup(target, :evade)
        else
          if r.hp_damage != 0 || (r.hit? && r.mp_damage == 0 && r.tp_damage == 0 && !r.hp_drain.nil? && r.success)
            if r.hp_damage < 0
              hud.popup(target, :heal, -r.hp_damage)
            else
              hud.popup(target, r.critical ? :critical : :damage, r.hp_damage)
            end
          end
          if r.mp_damage != 0
            hud.popup(target, r.mp_damage < 0 ? :mp_heal : :mp, r.mp_damage.abs)
          end
        end
      rescue StandardError => e
        BattleUI.hud&.fail(e)
      end

      def initialize(scene)
        @scene = scene
        @view = Viewport.new(0, 0, Graphics.width, Graphics.height)
        @view.z = 120
        # Enemy bars and the command panels sit under the game's windows
        # (skill and item lists open over them); the party HUD and popups
        # above.
        @field = Viewport.new(0, 0, Graphics.width, Graphics.height)
        @field.z = 95
        @top = Viewport.new(0, 0, Graphics.width, Graphics.height)
        @top.z = 160
        @skins = {}
        @t = 0
        @alpha = 0
        @popups = []
        @stacks = Hash.new(0)
        build_backdrop
        @cards = []
        @plates = []
        @panels = {}
        restyle_windows
        build_cards
        build_plates
      rescue StandardError => e
        fail(e)
      end

      def ivar(name)
        @scene.instance_variable_get(name)
      end

      def window(name)
        w = ivar(name)
        w.is_a?(Window) && !w.disposed? ? w : nil
      end

      def restyle_windows
        @scene.instance_variables.each do |name|
          w = ivar(name)
          next unless w.is_a?(Window) && !w.disposed?
          next if PLAIN.include?(name)
          @skins[w] = [w.windowskin, w.contents_opacity]
          if GHOSTS.include?(name)
            w.windowskin = BattleUI.ghost_skin
            w.contents_opacity = 0
          elsif w.opacity > 0
            w.windowskin = BattleUI.abyss_skin
          end
        end
        %i[@party_command_window @actor_command_window].each do |name|
          w = window(name)
          @panels[name] = CommandPanel.new(@field, w) if w
        end
      end

      def build_backdrop
        @backdrop = Sprite.new(@view)
        h = HUD_H + 50
        b = Bitmap.new(Graphics.width, h)
        b.gradient_fill_rect(0, 0, b.width, h - HUD_H + 2, Color.new(*INK, 0), Color.new(*INK, 205), true)
        b.gradient_fill_rect(0, h - HUD_H + 2, b.width, HUD_H - 2, Color.new(*INK, 215), Color.new(*INK, 245), true)
        # A thin gold rule across the top of the HUD, brightest in the middle.
        y = h - HUD_H + 2
        half = b.width / 2
        b.gradient_fill_rect(0, y, half, 1, BattleUI.color(GOLD, 0), BattleUI.color(GOLD, 120))
        b.gradient_fill_rect(half, y, b.width - half, 1, BattleUI.color(GOLD, 120), BattleUI.color(GOLD, 0))
        @backdrop.bitmap = b
        @backdrop.y = Graphics.height - h
        @backdrop.z = 0
      end

      def members
        $game_party.battle_members
      end

      def build_cards
        @cards.each(&:dispose)
        @members_key = members.map(&:object_id)
        n = [members.size, 1].max
        gap = 14
        width = [[(Graphics.width - 48 - gap * (n - 1)) / n, 380].min, 220].max
        total = width * n + gap * (n - 1)
        x0 = (Graphics.width - total) / 2
        y = Graphics.height - HUD_H + 6
        @cards = members.each_with_index.map do |actor, i|
          Card.new(@view, actor, x0 + i * (width + gap), y, width)
        end
      end

      def enemy_sprites
        sprites = ivar(:@spriteset)&.instance_variable_get(:@enemy_sprites)
        sprites.is_a?(Array) ? sprites : []
      end

      def build_plates
        @plates.each(&:dispose)
        @plates = enemy_sprites.map { |s| EnemyPlate.new(@field, s) }
        @plates_key = enemy_sprites.map(&:object_id)
      end

      def hud_top
        Graphics.height - HUD_H
      end

      def message_open?
        w = window(:@message_window)
        w && w.visible && w.openness > 0
      end

      # Moves the command windows above the HUD, at the left.
      def place_windows
        %i[@party_command_window @actor_command_window].each do |name|
          w = window(name)
          next unless w
          offx, offy = RGX.placement(w.viewport)
          w.x = 16 - offx
          w.y = hud_top - w.height - 8 - offy
        end
        # Target lists are picked on the field instead: their windows go
        # out of sight (and out of the mouse's reach).
        %i[@enemy_window @actor_window].each do |name|
          w = window(name)
          next unless w
          w.y = Graphics.height * 2
        end
      end

      def update
        return if @failed
        @t += 1
        build_cards if @members_key != members.map(&:object_id)
        build_plates if @plates_key != enemy_sprites.map(&:object_id)
        place_windows
        want = message_open? ? 0 : 255
        @alpha += (want - @alpha) * 0.25
        @alpha = want if (want - @alpha).abs < 2
        alpha = @alpha.round
        @backdrop.opacity = alpha

        actor_window = window(:@actor_window)
        picking_actor = actor_window&.active
        acting = BattleManager.actor
        @cards.each_with_index do |card, i|
          card.update(alpha, card.actor == acting, picking_actor && actor_window.index == i)
        end

        enemy_window = window(:@enemy_window)
        target = enemy_window&.active ? enemy_window.enemy : nil
        @plates.each { |p| p.update(alpha, p.sprite.battler == target, hud_top) }

        @panels.each_value(&:update)

        @popups.each(&:update)
        @popups.reject! do |p|
          next false unless p.done?
          p.dispose
          true
        end
        @stacks.delete_if { |_, (_, at)| @t - at > 24 }
      rescue StandardError => e
        fail(e)
      end

      def popup(battler, kind, value = nil)
        x, y = if battler.actor?
                 card = @cards.find { |c| c.actor == battler }
                 card&.hurt if card && %i[damage critical].include?(kind)
                 card ? card.popup_point : [Graphics.width / 2, hud_top]
               else
                 plate = @plates.find { |p| p.sprite.battler == battler }
                 plate ? plate.center : [battler.screen_x, battler.screen_y - 60]
               end
        count, = @stacks[battler.object_id]
        count = count.to_i
        @stacks[battler.object_id] = [count + 1, @t]
        @popups << Popup.new(@top, x, y, kind, value, count % 4)
      end

      # Mouse picking on the field for the hidden target windows.
      def pointer_act(window, kind)
        return nil if @failed || !window.active || !defined?(RGX::Mouse) || !RGX::Mouse.usable?
        return nil unless RGX::Mouse.moved? || RGX::Mouse.trigger?(RGX::Mouse::LEFT)
        mx, my = RGX::Mouse.x, RGX::Mouse.y
        hit = nil
        if kind == :enemy
          # The list's order is the troop's alive members.
          list = window.instance_variable_get(:@data) || $game_troop.alive_members
          @plates.reverse_each do |p|
            next unless p.hit?(mx, my)
            i = list.index(p.sprite.battler)
            if i
              hit = i
              break
            end
          end
        else
          @cards.each_with_index { |c, i| hit = i if c.hit?(mx, my) }
        end
        return nil unless hit
        if hit != window.index
          window.select(hit)
          Sound.play_cursor
        end
        if RGX::Mouse.trigger?(RGX::Mouse::LEFT)
          RGX::Mouse.take(RGX::Mouse::LEFT)
          return { C: :trigger }
        end
        nil
      end

      # Something went wrong: put the game's own look back and stop.
      def fail(e)
        return if @failed
        @failed = true
        RGX.log("battle UI turned off: #{e.class}: #{e.message}\n  #{(e.backtrace || []).first(4).join("\n  ")}")
        dispose
      end

      def dispose
        @skins&.each do |w, (skin, contents)|
          next if w.disposed?
          w.windowskin = skin
          w.contents_opacity = contents
        end
        @skins = {}
        @cards&.each(&:dispose)
        @plates&.each(&:dispose)
        @panels&.each_value(&:dispose)
        @popups&.each(&:dispose)
        @cards = []
        @plates = []
        @panels = {}
        @popups = []
        if @backdrop
          @backdrop.bitmap.dispose
          @backdrop.dispose
          @backdrop = nil
        end
        @view&.dispose
        @field&.dispose
        @top&.dispose
        @view = @field = @top = nil
        BattleUI.hud = nil if BattleUI.hud.equal?(self) && @failed
      end
    end
  end

  # Installs the battle hooks along with the engine's others, once the
  # game's classes exist.
  singleton_class.prepend(Module.new do
    def install_hooks
      super
    ensure
      RGX::BattleUI.install_hooks
    end
  end)
end
