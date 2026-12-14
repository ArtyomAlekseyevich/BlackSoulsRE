# Title screen dressing for the "Black Souls RE" rebrand.
#
# The game's own Scene_Title keeps doing all the work: its background art,
# music and command window (with its handlers and selection logic) are left
# alone. On top of that this file adds, once the game's classes exist:
#
#   - the "BLACK SOULS RE" wordmark (in place of the game's plain title text),
#     fading in, with a slowly pulsing glow behind it
#   - two layers of fog drifting across the background, a vignette, and a
#     slow brightness "breathing" of the background art
#   - embers rising through the scene
#   - a translucent panel behind the command window instead of its frame
#   - a small version line in the bottom-right corner
#
# The images come from mods/rebrand/Graphics/System (drawn by
# crates/tools/art/title_screen.py). Without them the title is left exactly
# as the game draws it.
module RGX
  module Title
    VERSION_TEXT = "Black Souls RE \xC2\xB7 engine build".dup.force_encoding(Encoding::UTF_8)
    LOGO_ZOOM = 0.5  # the logo images are drawn at twice the logical size
    EMBERS = 44

    class << self
      def bitmap(name)
        Bitmap.new("Graphics/System/#{name}")
      rescue StandardError
        nil
      end

      def install_hooks
        return if @installed
        @installed = true
        return unless defined?(Scene_Title) && Scene_Title.method_defined?(:create_foreground)
        Scene_Title.prepend(Module.new do
          def create_foreground
            @rgx_title = RGX::Title::Screen.new(@sprite1)
            @rgx_title = nil unless @rgx_title.ready?
            super
          end

          # The wordmark replaces the game's title text.
          def draw_game_title
            super unless @rgx_title
          end

          def create_command_window
            super
            @rgx_title&.attach_window(@command_window)
          end

          def update
            super
            @rgx_title&.update
          end

          def terminate
            super
            @rgx_title&.dispose
            @rgx_title = nil
          end
        end)
      end
    end

    # Everything the title screen adds, as one object the scene drives.
    class Screen
      def initialize(background)
        @background = background
        @t = 0
        @logo_bmp = Title.bitmap("RGX_TitleLogo")
        return unless @logo_bmp
        @glow_bmp = Title.bitmap("RGX_TitleGlow")
        @fog_bmp = Title.bitmap("RGX_TitleFog")
        @vignette_bmp = Title.bitmap("RGX_TitleVignette")
        @ember_bmp = Title.bitmap("RGX_TitleEmber")
        @w = Graphics.width
        @h = Graphics.height
        create_fog
        create_vignette
        create_embers
        create_logo
        create_version
      end

      def ready?
        !@logo_bmp.nil?
      end

      def create_fog
        return unless @fog_bmp
        @fog = [[0.35, 0.05, 1.6, 100], [-0.22, -0.03, 2.3, 80]].map do |vx, vy, zoom, opacity|
          plane = Plane.new
          plane.bitmap = @fog_bmp
          plane.z = 5
          plane.zoom_x = plane.zoom_y = zoom
          plane.opacity = opacity
          [plane, vx, vy, opacity, rand * 400, rand * 400]
        end
      end

      def create_vignette
        return unless @vignette_bmp
        @vignette = Sprite.new
        @vignette.bitmap = @vignette_bmp
        @vignette.zoom_x = @w.to_f / @vignette_bmp.width
        @vignette.zoom_y = @h.to_f / @vignette_bmp.height
        @vignette.z = 8
      end

      def create_embers
        return unless @ember_bmp
        @embers = Array.new(EMBERS) do
          s = Sprite.new
          s.bitmap = @ember_bmp
          s.ox = @ember_bmp.width / 2
          s.oy = @ember_bmp.height / 2
          s.blend_type = 1
          s.z = 12
          e = { sprite: s }
          spawn_ember(e, true)
          e
        end
      end

      # A new ember near the bottom (or anywhere, when the screen opens).
      def spawn_ember(e, anywhere = false)
        e[:x] = rand * @w
        e[:y] = anywhere ? rand * @h : @h + 8 + rand * 30
        e[:vy] = 0.18 + rand * 0.45
        e[:vx] = (rand - 0.5) * 0.15
        e[:phase] = rand * Math::PI * 2
        e[:sway] = 0.15 + rand * 0.35
        e[:life] = 0
        e[:span] = 360 + rand(520)
        e[:life] = rand(e[:span]) if anywhere
        e[:peak] = 150 + rand(106)
        zoom = 0.45 + rand * 0.75
        e[:sprite].zoom_x = e[:sprite].zoom_y = zoom
        # Small motes read as ash (dimmer, cooler), large ones as embers.
        e[:sprite].tone = zoom < 0.65 ? Tone.new(-60, -40, -10, 160) : Tone.new(0, 0, 0, 0)
      end

      def create_logo
        lw = @logo_bmp.width * LOGO_ZOOM
        lh = @logo_bmp.height * LOGO_ZOOM
        @logo_x = (@w - lw) / 2.0
        @logo_y = @h * 0.29 - lh / 2.0
        if @glow_bmp
          @glow = Sprite.new
          @glow.bitmap = @glow_bmp
          @glow.zoom_x = @glow.zoom_y = LOGO_ZOOM
          @glow.x = @logo_x
          @glow.y = @logo_y
          @glow.blend_type = 1
          @glow.z = 104
          @glow.opacity = 0
        end
        @logo = Sprite.new
        @logo.bitmap = @logo_bmp
        @logo.zoom_x = @logo.zoom_y = LOGO_ZOOM
        @logo.x = @logo_x
        @logo.z = 105
        @logo.opacity = 0
      end

      def create_version
        bmp = Bitmap.new(260, 18)
        bmp.font.name = ["VL PGothic", "VL Gothic", *Font.default_name]
        bmp.font.size = 13
        bmp.font.outline = true
        bmp.font.shadow = false
        bmp.font.color = Color.new(176, 168, 162)
        bmp.font.out_color = Color.new(0, 0, 0, 200)
        bmp.draw_text(0, 0, 260, 18, VERSION_TEXT, 2)
        @version = Sprite.new
        @version.bitmap = bmp
        @version.x = @w - 260 - 8
        @version.y = @h - 18 - 6
        @version.z = 105
        @version.opacity = 0
      end

      # Hides the window's frame and puts a soft dark band behind it.
      def attach_window(window)
        return unless window
        @window = window
        window.opacity = 0
        # Centred labels suit the centred band; selection is untouched.
        window.define_singleton_method(:alignment) { 1 }
        window.refresh
        pw = [window.width + 120, @w].min
        ph = window.height
        bmp = Bitmap.new(pw, ph)
        half = pw / 2
        dark = Color.new(6, 4, 6, 175)
        clear = Color.new(6, 4, 6, 0)
        bmp.gradient_fill_rect(0, 0, half, ph, clear, dark)
        bmp.gradient_fill_rect(half, 0, pw - half, ph, dark, clear)
        red = Color.new(150, 26, 28, 220)
        red0 = Color.new(150, 26, 28, 0)
        [0, ph - 1].each do |y|
          bmp.gradient_fill_rect(0, y, half, 1, red0, red)
          bmp.gradient_fill_rect(half, y, pw - half, 1, red, red0)
        end
        @panel = Sprite.new
        @panel.bitmap = bmp
        @panel.z = 99
        place_panel
      end

      def place_panel
        w = @window
        return unless @panel && w && !w.disposed?
        @panel.x = w.x + w.width / 2 - @panel.bitmap.width / 2
        @panel.y = w.y
        # Follows the window opening and closing, which grows from the middle.
        @panel.zoom_y = w.openness / 255.0
        @panel.oy = 0
        @panel.y = w.y + w.height / 2.0 * (1 - @panel.zoom_y)
        @panel.visible = w.visible
      end

      def update
        @t += 1
        update_background
        update_fog
        update_embers
        update_logo
        place_panel
      end

      def update_background
        return unless @background && !@background.disposed?
        v = -14 + 10 * Math.sin(@t * 2 * Math::PI / 420.0)
        @background.tone = Tone.new(v, v, v + 2, 0)
      end

      def update_fog
        return unless @fog
        @fog.each_with_index do |f, i|
          plane, vx, vy, opacity = f
          f[4] += vx
          f[5] += vy
          plane.ox = f[4]
          plane.oy = f[5]
          plane.opacity = opacity + 18 * Math.sin(@t / (150.0 + 70 * i) + i)
        end
      end

      def update_embers
        return unless @embers
        @embers.each do |e|
          e[:life] += 1
          e[:y] -= e[:vy]
          e[:x] += e[:vx] + Math.sin(@t / 60.0 + e[:phase]) * e[:sway] * 0.3
          if e[:life] >= e[:span] || e[:y] < -10
            spawn_ember(e)
            next
          end
          k = e[:life].to_f / e[:span]
          fade = k < 0.15 ? k / 0.15 : (k > 0.7 ? (1 - k) / 0.3 : 1.0)
          flicker = 0.8 + 0.2 * Math.sin(@t / 7.0 + e[:phase] * 3)
          s = e[:sprite]
          s.x = e[:x]
          s.y = e[:y]
          s.opacity = e[:peak] * fade * flicker
        end
      end

      def update_logo
        # Held back until the screen transition is over, then fades in while
        # settling a few pixels upwards.
        k = ((@t - 18) / 90.0).clamp(0.0, 1.0)
        ease = 1 - (1 - k)**3
        @logo.opacity = 255 * ease
        @logo.y = @logo_y + 8 * (1 - ease)
        if @glow
          pulse = 0.5 + 0.5 * Math.sin(@t * 2 * Math::PI / 200.0)
          @glow.opacity = ease * (110 + 90 * pulse)
          @glow.y = @logo.y
        end
        @version.opacity = 200 * ((@t - 60) / 60.0).clamp(0.0, 1.0)
      end

      def dispose
        [@glow, @logo, @vignette, @version, @panel].each { |s| s&.dispose }
        @fog&.each { |f| f[0].dispose }
        @embers&.each { |e| e[:sprite].dispose }
        # The images live outside the game's Cache, so they go with the scene.
        [@logo_bmp, @glow_bmp, @fog_bmp, @vignette_bmp, @ember_bmp,
         @version&.bitmap, @panel&.bitmap].each { |b| b.dispose if b && !b.disposed? }
      end
    end
  end

  # Installs the title hooks along with the engine's others, once the game's
  # classes exist.
  singleton_class.prepend(Module.new do
    def install_hooks
      super
    ensure
      RGX::Title.install_hooks
    end
  end)
end
