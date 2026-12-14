# Snappier stops for the player.
#
# Movement in the game is tile by tile: a step, once begun, always ends on
# the next tile. Let go of the direction keys halfway through a step and the
# player keeps sliding to that tile, which feels like a delay. Here a step
# the player is no longer holding a direction for finishes at three times its
# speed. It still ends on the same tile, so passability, events, followers
# and saves are as before; only the time it takes changes.
#
# Steps from move routes, click-to-move walks and vehicles are left alone.
# `RGX::Movement.snappy = false` turns it off.

module RGX
  module Movement
    @snappy = true

    class << self
      attr_reader :snappy

      def snappy=(v)
        @snappy = v ? true : false
      end

      # Whether the player's current step may finish faster.
      def hurry?(player)
        return false unless @snappy && player.moving?
        return false if player.instance_variable_get(:@move_route_forcing)
        return false if player.respond_to?(:in_vehicle?) && player.in_vehicle?
        return false if defined?(RGX::Mouse::Walk) && RGX::Mouse::Walk.walking?
        Input.dir8 == 0
      end

      def install_hooks
        return if @installed
        @installed = true
        return unless defined?(Game_Player) && Game_Player.method_defined?(:distance_per_frame)
        Game_Player.prepend(Module.new do
          def distance_per_frame
            d = super
            RGX::Movement.hurry?(self) ? d * 3 : d
          end
        end)
      end
    end
  end

  singleton_class.prepend(Module.new do
    def install_hooks
      super
    ensure
      RGX::Movement.install_hooks
    end
  end)
end
