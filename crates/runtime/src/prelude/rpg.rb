# The RPG data classes the game's database and map files are made of.
#
# Objects normally arrive through Marshal, which fills their fields directly,
# so most classes only declare fields. Constructors with defaults exist for
# the classes scripts build themselves. `rgx-run --check-data` verifies the
# field lists against a real game's data.

module RPG
  class AudioFile
    attr_accessor :name, :volume, :pitch

    def initialize(name = "", volume = 100, pitch = 100)
      @name, @volume, @pitch = name, volume, pitch
    end
  end

  class BGM < AudioFile
    attr_accessor :pos
    @@last = BGM.new

    def play(pos = 0)
      if @name.empty?
        Audio.bgm_stop
        @@last = BGM.new
      else
        Audio.bgm_play("Audio/BGM/" + @name, @volume, @pitch, pos)
        @@last = clone
      end
    end

    def replay; play(@pos); end

    def self.stop
      Audio.bgm_stop
      @@last = BGM.new
    end

    def self.fade(time)
      Audio.bgm_fade(time)
      @@last = BGM.new
    end

    def self.last
      @@last.pos = Audio.bgm_pos
      @@last
    end
  end

  class BGS < AudioFile
    attr_accessor :pos
    @@last = BGS.new

    def play(pos = 0)
      if @name.empty?
        Audio.bgs_stop
        @@last = BGS.new
      else
        Audio.bgs_play("Audio/BGS/" + @name, @volume, @pitch, pos)
        @@last = clone
      end
    end

    def replay; play(@pos); end

    def self.stop
      Audio.bgs_stop
      @@last = BGS.new
    end

    def self.fade(time)
      Audio.bgs_fade(time)
      @@last = BGS.new
    end

    def self.last
      @@last.pos = Audio.bgs_pos
      @@last
    end
  end

  class ME < AudioFile
    def play
      if @name.empty?
        Audio.me_stop
      else
        Audio.me_play("Audio/ME/" + @name, @volume, @pitch)
      end
    end

    def self.stop; Audio.me_stop; end
    def self.fade(time); Audio.me_fade(time); end
  end

  class SE < AudioFile
    def play
      Audio.se_play("Audio/SE/" + @name, @volume, @pitch) unless @name.empty?
    end

    def self.stop; Audio.se_stop; end
  end

  class EventCommand
    attr_accessor :code, :indent, :parameters

    def initialize(code = 0, indent = 0, parameters = [])
      @code, @indent, @parameters = code, indent, parameters
    end
  end

  class MoveCommand
    attr_accessor :code, :parameters

    def initialize(code = 0, parameters = [])
      @code, @parameters = code, parameters
    end
  end

  class MoveRoute
    attr_accessor :repeat, :skippable, :wait, :list

    def initialize
      @repeat = true
      @skippable = false
      @wait = false
      @list = [MoveCommand.new]
    end
  end

  class Map
    attr_accessor :display_name, :tileset_id, :width, :height, :scroll_type,
                  :specify_battleback, :battleback1_name, :battleback2_name,
                  :autoplay_bgm, :bgm, :autoplay_bgs, :bgs, :disable_dashing,
                  :encounter_list, :encounter_step, :parallax_name,
                  :parallax_loop_x, :parallax_loop_y, :parallax_sx, :parallax_sy,
                  :parallax_show, :note, :data, :events

    class Encounter
      attr_accessor :troop_id, :weight, :region_set
    end
  end

  class MapInfo
    attr_accessor :name, :parent_id, :order, :expanded, :scroll_x, :scroll_y
  end

  class Event
    attr_accessor :id, :name, :x, :y, :pages

    class Page
      attr_accessor :condition, :graphic, :move_type, :move_speed, :move_frequency,
                    :move_route, :walk_anime, :step_anime, :direction_fix, :through,
                    :priority_type, :trigger, :list

      class Condition
        attr_accessor :switch1_valid, :switch2_valid, :variable_valid,
                      :self_switch_valid, :item_valid, :actor_valid, :switch1_id,
                      :switch2_id, :variable_id, :variable_value, :self_switch_ch,
                      :item_id, :actor_id
      end

      class Graphic
        attr_accessor :tile_id, :character_name, :character_index, :direction, :pattern
      end
    end
  end

  class BaseItem
    attr_accessor :id, :name, :icon_index, :description, :features, :note

    class Feature
      attr_accessor :code, :data_id, :value

      def initialize(code = 0, data_id = 0, value = 0)
        @code, @data_id, @value = code, data_id, value
      end
    end
  end

  class Actor < BaseItem
    attr_accessor :nickname, :class_id, :initial_level, :max_level, :character_name,
                  :character_index, :face_name, :face_index, :equips
  end

  class Class < BaseItem
    attr_accessor :exp_params, :params, :learnings

    # Total experience needed to reach a level, from the four curve settings.
    def exp_for_level(level)
      lv = level.to_f
      basis, extra, acc_a, acc_b = @exp_params.map(&:to_f)
      (basis * ((lv - 1)**(0.9 + acc_a / 250)) * lv * (lv + 1) /
        (6 + lv**2 / 50 / acc_b) + (lv - 1) * extra).round.to_i
    end

    class Learning
      attr_accessor :level, :skill_id, :note
    end
  end

  class UsableItem < BaseItem
    attr_accessor :scope, :occasion, :speed, :success_rate, :repeats, :tp_gain,
                  :hit_type, :animation_id, :damage, :effects

    def for_opponent?; [1, 2, 3, 4, 5, 6].include?(@scope); end
    def for_friend?; [7, 8, 9, 10, 11].include?(@scope); end
    def for_dead_friend?; [9, 10].include?(@scope); end
    def for_user?; @scope == 11; end
    def for_one?; [1, 3, 7, 9, 11].include?(@scope); end
    def for_random?; [3, 4, 5, 6].include?(@scope); end
    def number_of_targets; for_random? ? @scope - 2 : 0; end
    def for_all?; [2, 8, 10].include?(@scope); end
    def need_selection?; [1, 7, 9].include?(@scope); end
    def battle_ok?; [0, 1].include?(@occasion); end
    def menu_ok?; [0, 2].include?(@occasion); end
    def certain?; @hit_type == 0; end
    def physical?; @hit_type == 1; end
    def magical?; @hit_type == 2; end

    class Damage
      attr_accessor :type, :element_id, :formula, :variance, :critical

      def none?; @type == 0; end
      def to_hp?; [1, 3, 5].include?(@type); end
      def to_mp?; [2, 4, 6].include?(@type); end
      def recover?; [3, 4].include?(@type); end
      def drain?; [5, 6].include?(@type); end
      def sign; recover? ? -1 : 1; end

      # `a` is the user, `b` the target and `v` the game variables; the
      # formula text refers to them by those names.
      def eval(a, b, v)
        [Kernel.eval(@formula), 0].max * sign rescue 0
      end
    end

    class Effect
      attr_accessor :code, :data_id, :value1, :value2

      def initialize(code = 0, data_id = 0, value1 = 0, value2 = 0)
        @code, @data_id, @value1, @value2 = code, data_id, value1, value2
      end
    end
  end

  class Skill < UsableItem
    attr_accessor :stype_id, :mp_cost, :tp_cost, :message1, :message2,
                  :required_wtype_id1, :required_wtype_id2
  end

  class Item < UsableItem
    attr_accessor :itype_id, :price, :consumable

    def key_item?; @itype_id == 2; end
  end

  class EquipItem < BaseItem
    attr_accessor :price, :etype_id, :params
  end

  class Weapon < EquipItem
    attr_accessor :wtype_id, :animation_id

    def performance; params[2] + params[4] + params.inject(:+); end
  end

  class Armor < EquipItem
    attr_accessor :atype_id

    def performance; params[3] + params[5] + params.inject(:+); end
  end

  class Enemy < BaseItem
    attr_accessor :battler_name, :battler_hue, :params, :exp, :gold, :drop_items, :actions
    attr_accessor :hit, :eva # leftover fields older editor versions wrote

    class DropItem
      attr_accessor :kind, :data_id, :denominator
    end

    class Action
      attr_accessor :skill_id, :condition_type, :condition_param1,
                    :condition_param2, :rating
    end
  end

  class State < BaseItem
    attr_accessor :restriction, :priority, :remove_at_battle_end,
                  :remove_by_restriction, :auto_removal_timing, :min_turns,
                  :max_turns, :remove_by_damage, :chance_by_damage,
                  :remove_by_walking, :steps_to_remove, :message1, :message2,
                  :message3, :message4
    attr_accessor :release_by_damage # leftover field older editor versions wrote
  end

  class Troop
    attr_accessor :id, :name, :members, :pages

    class Member
      attr_accessor :enemy_id, :x, :y, :hidden
    end

    class Page
      attr_accessor :condition, :span, :list

      class Condition
        attr_accessor :turn_ending, :turn_valid, :enemy_valid, :actor_valid,
                      :switch_valid, :turn_a, :turn_b, :enemy_index, :enemy_hp,
                      :actor_id, :actor_hp, :switch_id
      end
    end
  end

  class Animation
    attr_accessor :id, :name, :animation1_name, :animation1_hue, :animation2_name,
                  :animation2_hue, :position, :frame_max, :frames, :timings

    def to_screen?; @position == 3; end

    class Frame
      attr_accessor :cell_max, :cell_data
    end

    class Timing
      # `condition` is a leftover field older editor versions wrote.
      attr_accessor :frame, :se, :flash_scope, :flash_color, :flash_duration, :condition
    end
  end

  class Tileset
    attr_accessor :id, :mode, :name, :tileset_names, :flags, :note
  end

  class CommonEvent
    attr_accessor :id, :name, :trigger, :switch_id, :list

    def autorun?; @trigger == 1; end
    def parallel?; @trigger == 2; end
  end

  class System
    attr_accessor :game_title, :version_id, :japanese, :party_members,
                  :currency_unit, :elements, :skill_types, :weapon_types,
                  :armor_types, :switches, :variables, :boat, :ship, :airship,
                  :title1_name, :title2_name, :opt_draw_title, :opt_use_midi,
                  :opt_transparent, :opt_followers, :opt_slip_death,
                  :opt_floor_death, :opt_display_tp, :opt_extra_exp, :window_tone,
                  :title_bgm, :battle_bgm, :battle_end_me, :gameover_me, :sounds,
                  :test_battlers, :test_troop_id, :start_map_id, :start_x,
                  :start_y, :terms, :battleback1_name, :battleback2_name,
                  :battler_name, :battler_hue, :edit_map_id
    attr_accessor :magic_number, :_ # editor bookkeeping stored in the file

    class Vehicle
      attr_accessor :character_name, :character_index, :bgm, :start_map_id,
                    :start_x, :start_y
    end

    class Terms
      attr_accessor :basic, :params, :etypes, :commands
    end

    class TestBattler
      attr_accessor :actor_id, :level, :equips
    end
  end
end
