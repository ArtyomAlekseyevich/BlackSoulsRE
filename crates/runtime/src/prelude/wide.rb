# Widescreen: the game's screen is widened to the display's shape instead of
# being letterboxed. The height the game asks for is kept, so everything is
# the same size as before and more of the map is visible at the sides.
#
# The game's own layout code reads `Graphics.width`, so windows and menus
# follow by themselves. What cannot follow is art drawn for the original
# width; the hooks below place it:
#
# - maps smaller than the screen are centred instead of repeating
# - full-screen pictures (fog, vignettes, event art) are stretched to cover
# - other pictures keep their place relative to the centre of the screen
# - title, game-over and battle backgrounds are scaled to cover
#
# All hooks are on the standard RGSS3 classes and do nothing when the screen
# has its original width.

module RGX
  module Wide
    class << self
      # Extra logical pixels the screen has beyond the width the game set.
      def extra
        Graphics.width - Graphics.rgx_base_width
      end

      def active?
        extra > 0
      end

      # Left/top margin of a map that is smaller than the screen.
      def map_pad_x(map = $game_map)
        return 0 if map.nil? || map.loop_horizontal?
        [(Graphics.width - map.width * 32) / 2, 0].max
      end

      def map_pad_y(map = $game_map)
        return 0 if map.nil? || map.loop_vertical?
        [(Graphics.height - map.height * 32) / 2, 0].max
      end

      # A sprite that spans the game's original width exactly is full-screen
      # art (a background, a fog or vignette picture, event art). Returns the
      # x and horizontal zoom that make it span the widened screen, or nil.
      def fit_sprite(sprite, width)
        base = Graphics.rgx_base_width
        full = Graphics.width
        shown = width * sprite.zoom_x
        return nil if shown < base || shown >= full || sprite.angle != 0
        view = sprite.viewport
        return nil if view && (view.rect.width < full || view.ox != 0)
        left = sprite.x - sprite.ox * sprite.zoom_x
        # Placed at the left edge, or centred on either the old or new width.
        return nil unless left.abs < 1 || (left - (full - shown) / 2.0).abs < 1
        zoom = sprite.zoom_x * full / shown
        [sprite.ox * zoom, zoom]
      end

      # Scales a centred sprite so its picture covers the whole screen.
      def cover(sprite)
        bmp = sprite && sprite.bitmap
        return unless bmp && !bmp.disposed? && bmp.width > 0 && bmp.height > 0
        zoom = [Graphics.width.to_f / bmp.width, Graphics.height.to_f / bmp.height].max
        return if zoom <= 1.0
        sprite.ox = bmp.width / 2
        sprite.oy = bmp.height / 2
        sprite.x = Graphics.width / 2
        sprite.y = Graphics.height / 2
        sprite.zoom_x = sprite.zoom_y = zoom
      end

      def hook(name, method, &body)
        return unless Object.const_defined?(name)
        klass = Object.const_get(name)
        return unless klass.method_defined?(method) || klass.private_method_defined?(method)
        klass.prepend(Module.new(&body))
      end

      def install_hooks
        return if @installed
        @installed = true

        hook(:Game_Map, :screen_tile_x) do
          def screen_tile_x
            RGX::Wide.active? ? Graphics.width / 32.0 : super
          end

          # A map narrower than the screen stays put, centred by the viewport.
          def scroll_left(distance)
            super unless RGX::Wide.map_pad_x(self) > 0
          end

          def scroll_right(distance)
            super unless RGX::Wide.map_pad_x(self) > 0
          end

          def scroll_up(distance)
            super unless RGX::Wide.map_pad_y(self) > 0
          end

          def scroll_down(distance)
            super unless RGX::Wide.map_pad_y(self) > 0
          end
        end

        hook(:Game_Player, :center_x) do
          def center_x
            RGX::Wide.active? ? (Graphics.width / 32.0 - 1) / 2.0 : super
          end
        end

        hook(:Spriteset_Map, :update) do
          def update
            super
            rgx_fit_map_viewport
          end

          def rgx_fit_map_viewport
            view = @viewport1
            return unless view && !view.disposed?
            px, py = RGX::Wide.map_pad_x, RGX::Wide.map_pad_y
            want = [px, py, Graphics.width - px * 2, Graphics.height - py * 2]
            return if @rgx_map_rect == want
            @rgx_map_rect = want
            view.rect.set(*want)
          end
        end

        hook(:Sprite_Picture, :update) do
          def update
            super
            extra = RGX::Wide.extra
            bmp = bitmap
            return unless extra > 0 && bmp && !bmp.disposed? && @picture
            base = Graphics.rgx_base_width
            # Full-screen pictures are stretched when drawn; the rest keep
            # their place relative to the centre of the screen.
            unless bmp.width * zoom_x >= base
              self.x = @picture.x + extra / 2
            end
          end
        end

        hook(:Scene_Title, :center_sprite) do
          def center_sprite(sprite)
            super
            RGX::Wide.cover(sprite)
          end
        end

        hook(:Spriteset_Battle, :center_sprite) do
          def center_sprite(sprite)
            super
            RGX::Wide.cover(sprite)
          end
        end

        hook(:Scene_Gameover, :create_background) do
          def create_background
            super
            RGX::Wide.cover(@sprite)
          end
        end

        # Enemy positions are authored for the original width.
        hook(:Sprite_Battler, :update_position) do
          def update_position
            super
            return unless @battler && @battler.enemy? && RGX::Wide.active?
            self.x += RGX::Wide.extra / 2
            # Gauges some battle scripts hang on the sprite (the ATB enemy
            # AP gauge) were placed by `super` before the shift: place again.
            @gauge_sprite.update_rect(x, y, z) if @gauge_sprite.respond_to?(:update_rect)
          end
        end
      end
    end
  end
end
