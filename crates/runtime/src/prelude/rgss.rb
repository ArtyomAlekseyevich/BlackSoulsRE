# The RGSS3 built-in classes and modules, as the game's scripts expect them.
#
# Scripts own the objects; the engine draws them. Each frame `RGX.build_scene`
# walks every live drawable, sorts them back to front and writes them out as a
# flat list of numbers for the renderer.

class Color
  attr_reader :red, :green, :blue, :alpha

  # With no arguments the colour is fully transparent; with three, opaque.
  def initialize(*args)
    args.empty? ? set(0, 0, 0, 0) : set(*args)
  end

  def set(r, g = 0, b = 0, a = 255)
    r, g, b, a = r.red, r.green, r.blue, r.alpha if r.is_a?(Color)
    self.red, self.green, self.blue, self.alpha = r, g, b, a
    self
  end

  def red=(v);   @red   = v.to_f.clamp(0.0, 255.0); end
  def green=(v); @green = v.to_f.clamp(0.0, 255.0); end
  def blue=(v);  @blue  = v.to_f.clamp(0.0, 255.0); end
  def alpha=(v); @alpha = v.to_f.clamp(0.0, 255.0); end

  def ==(o)
    o.is_a?(Color) && to_a == o.to_a
  end

  def to_a; [@red, @green, @blue, @alpha]; end
  def _dump(_depth); to_a.pack("d4"); end
  def self._load(s); new(*s.unpack("d4")); end

  # Packed as 0xRRGGBBAA for the engine.
  def rgx_pack
    (@red.to_i << 24) | (@green.to_i << 16) | (@blue.to_i << 8) | @alpha.to_i
  end
end

class Tone
  attr_reader :red, :green, :blue, :gray

  def initialize(r = 0, g = 0, b = 0, gray = 0)
    set(r, g, b, gray)
  end

  def set(r, g = 0, b = 0, gray = 0)
    r, g, b, gray = r.red, r.green, r.blue, r.gray if r.is_a?(Tone)
    self.red, self.green, self.blue, self.gray = r, g, b, gray
    self
  end

  def red=(v);   @red   = v.to_f.clamp(-255.0, 255.0); end
  def green=(v); @green = v.to_f.clamp(-255.0, 255.0); end
  def blue=(v);  @blue  = v.to_f.clamp(-255.0, 255.0); end
  def gray=(v);  @gray  = v.to_f.clamp(0.0, 255.0); end

  def ==(o)
    o.is_a?(Tone) && to_a == o.to_a
  end

  def to_a; [@red, @green, @blue, @gray]; end
  def _dump(_depth); to_a.pack("d4"); end
  def self._load(s); new(*s.unpack("d4")); end
end

class Rect
  attr_accessor :x, :y, :width, :height

  def initialize(x = 0, y = 0, w = 0, h = 0)
    set(x, y, w, h)
  end

  def set(x, y = 0, w = 0, h = 0)
    x, y, w, h = x.x, x.y, x.width, x.height if x.is_a?(Rect)
    @x, @y, @width, @height = x.to_i, y.to_i, w.to_i, h.to_i
    self
  end

  def empty
    set(0, 0, 0, 0)
  end

  def ==(o)
    o.is_a?(Rect) && to_a == o.to_a
  end

  def to_a; [@x, @y, @width, @height]; end
  def _dump(_depth); to_a.pack("l4"); end
  def self._load(s); new(*s.unpack("l4")); end
end

# A 1 to 3 dimensional array of signed 16-bit integers.
class Table
  attr_reader :xsize, :ysize, :zsize

  def initialize(x, y = 1, z = 1)
    @dim = 1 + (y > 1 || z > 1 ? 1 : 0) + (z > 1 ? 1 : 0)
    @xsize, @ysize, @zsize = x, y, z
    @data = Array.new(x * y * z, 0)
  end

  def [](x, y = 0, z = 0)
    return nil if x < 0 || y < 0 || z < 0 || x >= @xsize || y >= @ysize || z >= @zsize
    @data[x + @xsize * (y + @ysize * z)]
  end

  def []=(x, *rest)
    value = rest.pop
    y, z = rest[0] || 0, rest[1] || 0
    return if x < 0 || y < 0 || z < 0 || x >= @xsize || y >= @ysize || z >= @zsize
    @data[x + @xsize * (y + @ysize * z)] = ((value.to_i + 0x8000) & 0xffff) - 0x8000
    @version = (@version || 0) + 1
  end

  def resize(x, y = 1, z = 1)
    old = self.dup
    initialize(x, y, z)
    [x, old.xsize].min.times do |i|
      [y, old.ysize].min.times do |j|
        [z, old.zsize].min.times { |k| self[i, j, k] = old[i, j, k] }
      end
    end
    self
  end

  def initialize_copy(other)
    super
    @data = @data.dup
    # Ruby copies finalizers onto a duplicate; left in place, collecting the
    # copy would release the original's table in the engine.
    ObjectSpace.undefine_finalizer(self)
    @rgx_id = @rgx_sent = nil
  end

  # Sends the contents to the engine if they changed; returns the table's number.
  def rgx_sync
    unless @rgx_id
      @rgx_id = RGX.next_id
      ObjectSpace.define_finalizer(self, Table.rgx_finalizer(@rgx_id))
    end
    @version ||= 0
    if @rgx_sent != @version
      RGX.table_set(@rgx_id, @xsize, @ysize, @zsize, @data.pack("s<*"))
      @rgx_sent = @version
    end
    @rgx_id
  end

  def self.rgx_finalizer(id)
    proc { RGX.table_free(id) }
  end

  def _dump(_depth)
    [@dim, @xsize, @ysize, @zsize, @data.size].pack("l5") + @data.pack("s*")
  end

  def self._load(s)
    dim, x, y, z, size = s.unpack("l5")
    t = allocate
    t.instance_variable_set(:@dim, dim)
    t.instance_variable_set(:@xsize, x)
    t.instance_variable_set(:@ysize, y)
    t.instance_variable_set(:@zsize, z)
    t.instance_variable_set(:@data, s.byteslice(20, size * 2).unpack("s*"))
    t
  end
end

class Font
  class << self
    attr_accessor :default_name, :default_size, :default_bold, :default_italic,
                  :default_shadow, :default_outline, :default_color, :default_out_color

    def exist?(name)
      RGX.font_exist(name.to_s)
    end
  end

  self.default_name = ["VL Gothic"]
  self.default_size = 24
  self.default_bold = false
  self.default_italic = false
  self.default_shadow = false
  self.default_outline = true
  self.default_color = Color.new(255, 255, 255, 255)
  self.default_out_color = Color.new(0, 0, 0, 128)

  attr_accessor :name, :size, :bold, :italic, :shadow, :outline, :color, :out_color

  def initialize(name = Font.default_name, size = Font.default_size)
    @name, @size = name, size
    @bold = Font.default_bold
    @italic = Font.default_italic
    @shadow = Font.default_shadow
    @outline = Font.default_outline
    @color = Font.default_color.dup
    @out_color = Font.default_out_color.dup
  end

  def initialize_copy(other)
    super
    @color = @color.dup
    @out_color = @out_color.dup
  end

  def rgx_names; Array(@name).map(&:to_s); end

  def rgx_flags
    (@bold ? 1 : 0) | (@italic ? 2 : 0) | (@outline ? 4 : 0) | (@shadow ? 8 : 0)
  end
end

module RGX
  @next_id = 0
  @live = ObjectSpace::WeakMap.new
  @last_scene = nil

  class << self
    def next_id
      @next_id += 1
    end

    # Drawables are tracked weakly: one dropped without `dispose` disappears
    # when it is collected, as in the original runtime.
    def register(obj)
      @live[obj] = true
      next_id
    end

    # The whole screen as a packed list of numbers. The field order is the
    # contract with `decode` in the engine's draw module.
    def build_scene
      items = []
      @live.keys.each { |o| o.rgx_collect(items) unless o.disposed? }
      items.sort_by!(&:first)
      buf = []
      items.each { |_, obj, pass| obj.rgx_emit(buf, pass) }
      buf.pack("E*")
    end

    # Sort key for something inside `viewport` (or on the bare screen):
    # viewports and bare objects order by z, then y, then age; objects inside
    # a viewport order the same way among themselves.
    def sort_key(viewport, z, y, seq)
      if viewport
        [viewport.z, 0, viewport.rgx_seq, z, y, seq]
      else
        [z, y, seq, 0, 0, 0]
      end
    end

    # Screen offset and clip rectangle for something inside `viewport`.
    def placement(viewport)
      if viewport
        r = viewport.rect
        [r.x - viewport.ox, r.y - viewport.oy, r.x, r.y, r.width, r.height]
      else
        [0, 0, 0, 0, Graphics.width, Graphics.height]
      end
    end

    def shown?(viewport)
      viewport.nil? || (!viewport.disposed? && viewport.visible)
    end

    # Test aid: RGX_EVAL="120:code;;300:code" evaluates each snippet when the
    # given number of frames has been shown, and logs the result.
    def debug_tick
      @debug ||= ENV["RGX_EVAL"].to_s.split(";;").map { |s| s.split(":", 2) }.to_h { |f, c| [f.to_i, c] }
      @ticks = (@ticks || 0) + 1
      code = @debug[@ticks]
      log("eval@#{@ticks}: #{eval(code, TOPLEVEL_BINDING).inspect}") if code
    rescue StandardError, SyntaxError => e
      log("eval@#{@ticks} failed: #{e.class}: #{e.message}")
    end

    # A restart drops everything on screen, as the original runtime does.
    def reset_graphics
      @live.keys.each { |o| o.dispose unless o.disposed? }
      Graphics.rgx_reset
      Audio.bgm_stop
      Audio.bgs_stop
      Audio.me_stop
      Audio.se_stop
    end

    # Tells the engine which map the player is on, so files under a mod's
    # `maps/NNN/` folder replace the normal ones there. Images the game has
    # cached are dropped when the answer could differ between the two maps.
    def enter_map(map_id)
      return unless set_map(map_id.to_i)
      Cache.clear if defined?(Cache) && Cache.respond_to?(:clear)
    end

    # Hooks the game's map class once its scripts are loaded. A map restored
    # from a save never passes through `setup`, so `rgx_present` also checks.
    def install_hooks
      return unless defined?(Game_Map) && Game_Map.method_defined?(:setup)
      Game_Map.prepend(Module.new do
        def setup(map_id, *rest)
          RGX.enter_map(map_id)
          super
        end
      end)
    ensure
      RGX::Translation.install_hooks
      RGX::Wide.install_hooks
    end

    def watch_map
      map = $game_map
      enter_map(map.map_id) if map && map.respond_to?(:map_id) && map.map_id.to_i > 0
    end

    # Logs each scene change, so a headless run shows how far the game got.
    def trace_scene
      return unless defined?(SceneManager)
      scene = SceneManager.scene.class
      return if scene == @last_scene
      @last_scene = scene
      log("frame #{Graphics.frame_count}: #{scene}")
    end

    # Runs every script in order. Returns nil on a clean exit, or a report.
    def run_all(scripts)
      current = nil
      scripts.each do |name, source|
        current = name
        eval(source, TOPLEVEL_BINDING, name, 1)
      end
      nil
    rescue SystemExit, SignalException
      # Quitting from the game or being told to stop from outside is not an error.
      nil
    rescue Exception => e
      trace = (e.backtrace || []).first(12).join("\n  ")
      "#{e.class}: #{e.message}\n  while running script #{current.inspect}\n  #{trace}"
    end

    # Loads every data file and lists fields that no RPG class exposes.
    def check_data
      missing = Hash.new(0)
      seen = {}
      walk = lambda do |obj|
        case obj
        when Array then obj.each { |v| walk.call(v) }
        when Hash then obj.each_value { |v| walk.call(v) }
        else
          return if !obj.class.name.to_s.start_with?("RPG::") || seen[obj.object_id]
          seen[obj.object_id] = true
          obj.instance_variables.each do |iv|
            name = iv.to_s.delete("@")
            missing["#{obj.class}##{name}"] += 1 unless obj.respond_to?(name)
            walk.call(obj.instance_variable_get(iv))
          end
        end
      end
      files = RGX.list("data/").reject { |f| f.downcase.end_with?("scripts.rvdata2") }
      files.each { |f| walk.call(load_data(f)) }
      ["#{files.size} data files, #{seen.size} objects"] +
        missing.sort.map { |k, n| "missing #{k} (#{n} objects)" }
    end
  end

  # Shared by everything that can be flashed with a colour.
  module Flash
    def flash(color, duration)
      @flash_color = color && color.dup
      @flash_hidden = color.nil?
      @flash_total = @flash_left = [duration.to_i, 1].max
    end

    def update
      return unless @flash_left && @flash_left > 0
      @flash_left -= 1
      @flash_hidden = false if @flash_left == 0
    end

    # The flash colour as [r, g, b, a] at its current strength, or nil.
    def rgx_flash
      return nil unless @flash_left && @flash_left > 0 && @flash_color
      c = @flash_color
      [c.red, c.green, c.blue, c.alpha * @flash_left / @flash_total]
    end
  end
end

class Bitmap
  attr_reader :width, :height, :rgx_id
  attr_accessor :font

  def initialize(a, b = nil)
    if a.is_a?(String)
      loaded = RGX.bmp_load(a)
      raise Errno::ENOENT, a unless loaded
      @rgx_id, @width, @height = loaded
    else
      raise RGSSError, "failed to create bitmap" if a.to_i <= 0 || b.to_i <= 0
      @width, @height = a.to_i, b.to_i
      @rgx_id = RGX.bmp_new(@width, @height)
    end
    rgx_setup
  end

  # Wraps a bitmap the engine already made, such as a screen snapshot.
  def self.rgx_wrap(id, width, height)
    b = allocate
    b.instance_variable_set(:@rgx_id, id)
    b.instance_variable_set(:@width, width)
    b.instance_variable_set(:@height, height)
    b.send(:rgx_setup)
    b
  end

  def self.rgx_finalizer(id)
    proc { RGX.bmp_free(id) }
  end

  def initialize_copy(other)
    super
    # Ruby copies finalizers onto a duplicate; left in place, collecting the
    # copy would release the original's pixels in the engine.
    ObjectSpace.undefine_finalizer(self)
    @rgx_id = RGX.bmp_dup(other.rgx_id)
    @font = other.font.dup
    @disposed = false
    ObjectSpace.define_finalizer(self, Bitmap.rgx_finalizer(@rgx_id))
  end

  def dispose
    return if @disposed
    @disposed = true
    ObjectSpace.undefine_finalizer(self)
    RGX.bmp_free(@rgx_id)
  end

  def disposed?; @disposed; end
  def rect; Rect.new(0, 0, @width, @height); end

  def blt(x, y, src, src_rect, opacity = 255)
    return if @disposed || src.disposed?
    r = src_rect
    RGX.bmp_blt(@rgx_id, x, y, src.rgx_id, r.x, r.y, r.width, r.height, opacity)
  end

  def stretch_blt(dest, src, src_rect, opacity = 255)
    return if @disposed || src.disposed?
    d, r = dest, src_rect
    RGX.bmp_stretch_blt(@rgx_id, d.x, d.y, d.width, d.height,
                        src.rgx_id, r.x, r.y, r.width, r.height, opacity)
  end

  def fill_rect(*args)
    return if @disposed
    x, y, w, h, color = rgx_rect_args(args)
    RGX.bmp_fill(@rgx_id, x, y, w, h, color.rgx_pack)
  end

  def gradient_fill_rect(*args)
    return if @disposed
    x, y, w, h, c1, c2, vertical = rgx_rect_args(args)
    RGX.bmp_gradient(@rgx_id, x, y, w, h, c1.rgx_pack, c2.rgx_pack, vertical ? true : false)
  end

  def clear
    RGX.bmp_clear(@rgx_id) unless @disposed
  end

  def clear_rect(*args)
    return if @disposed
    x, y, w, h = rgx_rect_args(args)
    RGX.bmp_clear_rect(@rgx_id, x, y, w, h)
  end

  def get_pixel(x, y)
    return Color.new(0, 0, 0, 0) if @disposed
    Color.new(*RGX.bmp_get_pixel(@rgx_id, x, y))
  end

  def set_pixel(x, y, color)
    RGX.bmp_set_pixel(@rgx_id, x, y, color.rgx_pack) unless @disposed
  end

  def hue_change(hue)
    RGX.bmp_hue(@rgx_id, hue) unless @disposed
  end

  def blur
    RGX.bmp_blur(@rgx_id) unless @disposed
  end

  def radial_blur(angle, division)
    RGX.bmp_radial_blur(@rgx_id, angle, division) unless @disposed
  end

  def draw_text(*args)
    return if @disposed
    x, y, w, h, str, align = rgx_rect_args(args)
    f = @font
    str = RGX.translate(str.to_s)
    RGX.bmp_draw_text(@rgx_id, x, y, w, h, str, align.to_i, f.rgx_names,
                      f.size, f.rgx_flags, f.color.rgx_pack, f.out_color.rgx_pack)
  end

  def text_size(str)
    w, h = RGX.bmp_text_size(RGX.translate(str.to_s), @font.rgx_names, @font.size, @font.rgx_flags)
    Rect.new(0, 0, w, h)
  end

  private

  def rgx_setup
    @font = Font.new
    @disposed = false
    ObjectSpace.define_finalizer(self, Bitmap.rgx_finalizer(@rgx_id))
  end

  # Methods take either a Rect or four numbers first; this returns the
  # four numbers followed by the remaining arguments.
  def rgx_rect_args(args)
    if args[0].is_a?(Rect)
      r = args[0]
      [r.x, r.y, r.width, r.height, *args[1..]]
    else
      args
    end
  end
end

module RGX
  # Common to every drawable: disposal and registration for drawing.
  module Drawable
    attr_reader :rgx_seq

    def dispose; @disposed = true; end
    def disposed?; @disposed ? true : false; end

    private

    def rgx_register
      @rgx_seq = RGX.register(self)
    end
  end
end

class Viewport
  include RGX::Drawable
  include RGX::Flash
  attr_accessor :rect, :visible, :z, :ox, :oy, :color, :tone

  def initialize(*args)
    @rect = case args.size
            when 0 then Rect.new(0, 0, Graphics.width, Graphics.height)
            when 1 then args[0].dup
            else Rect.new(*args)
            end
    @visible = true
    @z = @ox = @oy = 0
    @color = Color.new(0, 0, 0, 0)
    @tone = Tone.new
    rgx_register
  end

  # A viewport draws nothing itself except its colour, laid over its contents.
  def rgx_collect(items)
    return unless @visible
    return unless @color.alpha > 0 || rgx_flash
    items << [[@z, 0, @rgx_seq, Float::INFINITY, 0, 0], self, 0]
  end

  def rgx_emit(buf, _pass)
    r = @rect
    clip = [r.x, r.y, r.width, r.height]
    overlays = [rgx_flash]
    overlays << [@color.red, @color.green, @color.blue, @color.alpha] if @color.alpha > 0
    overlays.compact.each do |red, green, blue, alpha|
      buf.push(0, 0, 0, 0, 0, 1, 1, r.x, r.y, 0, 0, r.width, r.height, 1, 1, 0,
               alpha, 0, red, green, blue, 255, 0, 0, 0, 0, *clip, 0, 0, 0, 0, 0, 255)
    end
  end
end

class Sprite
  include RGX::Drawable
  include RGX::Flash
  attr_accessor :viewport, :visible, :x, :y, :z, :ox, :oy, :zoom_x, :zoom_y, :angle,
                :wave_amp, :wave_length, :wave_speed, :wave_phase, :mirror,
                :bush_depth, :bush_opacity, :blend_type, :color, :tone, :src_rect
  attr_reader :bitmap, :opacity

  def initialize(viewport = nil)
    @viewport = viewport
    @bitmap = nil
    @visible = true
    @x = @y = @z = @ox = @oy = 0
    @zoom_x = @zoom_y = 1.0
    @angle = 0
    @wave_amp = 0
    @wave_length = 180
    @wave_speed = 360
    @wave_phase = 0.0
    @mirror = false
    @bush_depth = 0
    @bush_opacity = 128
    @opacity = 255
    @blend_type = 0
    @color = Color.new(0, 0, 0, 0)
    @tone = Tone.new
    @src_rect = Rect.new
    rgx_register
  end

  def bitmap=(b)
    @bitmap = b
    @src_rect = b.rect if b && !b.disposed?
  end

  def opacity=(v); @opacity = v.to_i.clamp(0, 255); end
  def width; @src_rect.width; end
  def height; @src_rect.height; end

  def rgx_collect(items)
    return unless @visible && @opacity > 0 && !@flash_hidden
    return unless @bitmap && !@bitmap.disposed? && RGX.shown?(@viewport)
    items << [RGX.sort_key(@viewport, @z, @y, @rgx_seq), self, 0]
  end

  def rgx_emit(buf, _pass)
    offx, offy, cx, cy, cw, ch = RGX.placement(@viewport)
    tone = @tone
    tr, tg, tb, tgray = tone.red, tone.green, tone.blue, tone.gray
    if @viewport
      vt = @viewport.tone
      tr += vt.red
      tg += vt.green
      tb += vt.blue
      tgray = [tgray + vt.gray, 255].min
    end
    c = @color
    red, green, blue, alpha = rgx_flash || [c.red, c.green, c.blue, c.alpha]
    r = @src_rect
    x, zoom_x = @x, @zoom_x
    # Widescreen: art made for the game's own width is stretched to cover.
    if Graphics.width != Graphics.rgx_base_width && (fit = RGX::Wide.fit_sprite(self, r.width))
      x, zoom_x = fit
    end
    buf.push(0, @rgx_seq, @bitmap.rgx_id, r.x, r.y, r.width, r.height,
             offx + x, offy + @y, @ox, @oy, r.width, r.height, zoom_x, @zoom_y,
             @angle, @opacity, @blend_type, red, green, blue, alpha, tr, tg, tb, tgray,
             cx, cy, cw, ch, 0, 0, 0, @mirror ? 1 : 0, @bush_depth, @bush_opacity)
  end
end

class Plane
  include RGX::Drawable
  attr_accessor :bitmap, :viewport, :visible, :z, :ox, :oy, :zoom_x, :zoom_y,
                :opacity, :blend_type, :color, :tone

  def initialize(viewport = nil)
    @viewport = viewport
    @bitmap = nil
    @visible = true
    @z = @ox = @oy = 0
    @zoom_x = @zoom_y = 1.0
    @opacity = 255
    @blend_type = 0
    @color = Color.new(0, 0, 0, 0)
    @tone = Tone.new
    rgx_register
  end

  def rgx_collect(items)
    return unless @visible && @opacity > 0
    return unless @bitmap && !@bitmap.disposed? && RGX.shown?(@viewport)
    items << [RGX.sort_key(@viewport, @z, 0, @rgx_seq), self, 0]
  end

  # One quad covering the viewport, with the bitmap repeated across it.
  def rgx_emit(buf, _pass)
    _, _, cx, cy, cw, ch = RGX.placement(@viewport)
    zx = @zoom_x.to_f <= 0 ? 1.0 : @zoom_x.to_f
    zy = @zoom_y.to_f <= 0 ? 1.0 : @zoom_y.to_f
    vox = @viewport ? @viewport.ox : 0
    voy = @viewport ? @viewport.oy : 0
    t, c = @tone, @color
    buf.push(0, @rgx_seq, @bitmap.rgx_id, 0, 0, 0, 0, cx, cy, 0, 0, cw / zx, ch / zy,
             zx, zy, 0, @opacity, @blend_type, c.red, c.green, c.blue, c.alpha,
             t.red, t.green, t.blue, t.gray, cx, cy, cw, ch,
             1, (@ox + vox) / zx, (@oy + voy) / zy, 0, 0, 255)
  end
end

class Window
  include RGX::Drawable
  attr_accessor :windowskin, :contents, :cursor_rect, :viewport, :active, :visible,
                :arrows_visible, :pause, :x, :y, :width, :height, :z, :ox, :oy,
                :padding_bottom, :opacity, :back_opacity, :contents_opacity, :tone
  attr_reader :padding, :openness

  def initialize(x = 0, y = 0, width = 0, height = 0)
    @x, @y, @width, @height = x, y, width, height
    @windowskin = nil
    @contents = Bitmap.new(1, 1)
    @cursor_rect = Rect.new
    @viewport = nil
    @active = true
    @visible = true
    @arrows_visible = true
    @pause = false
    @z = 100
    @ox = @oy = 0
    @padding = @padding_bottom = 12
    @opacity = 255
    @back_opacity = 192
    @contents_opacity = 255
    @openness = 255
    @tone = Tone.new
    @rgx_count = 0
    rgx_register
  end

  def padding=(v)
    @padding = @padding_bottom = v
  end

  def openness=(v); @openness = v.to_i.clamp(0, 255); end

  def move(x, y, width, height)
    @x, @y, @width, @height = x, y, width, height
  end

  def open?; @openness == 255; end
  def close?; @openness == 0; end

  # Advances the cursor blink and pause-sign animation.
  def update
    @rgx_count += 1
  end

  def rgx_collect(items)
    return unless @visible && @openness > 0 && RGX.shown?(@viewport)
    return unless @windowskin && !@windowskin.disposed?
    items << [RGX.sort_key(@viewport, @z, 0, @rgx_seq), self, 0]
  end

  def rgx_emit(buf, _pass)
    offx, offy, cx, cy, cw, ch = RGX.placement(@viewport)
    contents = @contents && !@contents.disposed? ? @contents : nil
    # The cursor of the active window pulses between full and half strength.
    phase = @rgx_count % 40
    blink = @active ? 255 - 6 * (phase < 20 ? phase : 40 - phase) : 255
    cur, t = @cursor_rect, @tone
    buf.push(2, @rgx_seq, offx + @x, offy + @y, @width, @height,
             @windowskin.rgx_id, contents ? contents.rgx_id : 0,
             contents ? contents.width : 0, contents ? contents.height : 0,
             cur.x, cur.y, cur.width, cur.height, @ox, @oy, @padding, @padding_bottom,
             @opacity, @back_opacity, @contents_opacity, @openness,
             t.red, t.green, t.blue, t.gray, blink, @pause ? 1 : 0, @rgx_count / 16,
             @arrows_visible ? 1 : 0, cx, cy, cw, ch)
  end
end

class Tilemap
  include RGX::Drawable
  attr_accessor :map_data, :flash_data, :flags, :viewport, :visible, :ox, :oy
  attr_reader :bitmaps

  def initialize(viewport = nil)
    @viewport = viewport
    @bitmaps = Array.new(9)
    @visible = true
    @ox = @oy = 0
    @rgx_count = 0
    rgx_register
  end

  # Advances the water animation.
  def update
    @rgx_count += 1
  end

  # Two passes: the ground, and the tiles drawn over characters.
  def rgx_collect(items)
    return unless @visible && @map_data && @flags && RGX.shown?(@viewport)
    items << [RGX.sort_key(@viewport, 0, 0, @rgx_seq), self, 0]
    items << [RGX.sort_key(@viewport, 200, 0, @rgx_seq), self, 1]
  end

  def rgx_emit(buf, pass)
    _, _, cx, cy, cw, ch = RGX.placement(@viewport)
    vox = @viewport ? @viewport.ox : 0
    voy = @viewport ? @viewport.oy : 0
    t = @viewport ? @viewport.tone : nil
    ids = @bitmaps.map { |b| b && !b.disposed? ? b.rgx_id : 0 }
    buf.push(1, @rgx_seq, pass, @map_data.rgx_sync, @flags.rgx_sync, *ids,
             @ox + vox, @oy + voy, cx, cy, cw, ch, cx, cy, cw, ch, @rgx_count / 30,
             t ? t.red : 0, t ? t.green : 0, t ? t.blue : 0, t ? t.gray : 0)
  end
end

module Graphics
  @frame_rate = 60
  @frame_count = 0
  @brightness = 255
  @width = 544
  @height = 416
  @base_width = 544
  @aspect = nil
  @frozen = false
  @mix = nil

  class << self
    attr_accessor :frame_count
    attr_reader :frame_rate, :brightness, :width, :height

    def frame_rate=(v); @frame_rate = v.to_i.clamp(10, 120); end
    def brightness=(v); @brightness = v.to_i.clamp(0, 255); end

    def update
      @frame_count += 1
      RGX.trace_scene
      rgx_present
    end

    def wait(duration)
      duration.times { update }
    end

    def fadeout(duration)
      duration.times do |i|
        self.brightness = 255 - 255 * (i + 1) / duration
        rgx_present
      end
      self.brightness = 0
    end

    def fadein(duration)
      duration.times do |i|
        self.brightness = 255 * (i + 1) / duration
        rgx_present
      end
      self.brightness = 255
    end

    # Holds the current picture on screen until `transition` replaces it.
    def freeze
      return if @frozen
      exit unless RGX.freeze_frame(RGX.build_scene, @width, @height, @brightness, @frame_rate)
      @frozen = true
      @mix = [0.0, 0, 0]
    end

    # Blends from the frozen picture to the current one. `filename` names a
    # greyscale image that shapes the blend into a wipe.
    # Like the original runtime, it also brings brightness back to full, so
    # a scene entered after `fadeout` (e.g. "To Title") does not stay black.
    def transition(duration = 10, filename = "", vague = 40)
      self.brightness = 255
      return unless @frozen
      mask = filename.to_s.empty? ? nil : (Bitmap.new(filename) rescue nil)
      duration.to_i.times do |i|
        @mix = [(i + 1).to_f / duration, mask ? mask.rgx_id : 0, vague]
        rgx_present
      end
      @frozen = false
      @mix = nil
      mask.dispose if mask
    end

    def snap_to_bitmap
      Bitmap.rgx_wrap(RGX.snapshot(RGX.build_scene, @width, @height), @width, @height)
    end

    def frame_reset; end

    def rgx_reset
      @frozen = false
      @mix = nil
      @brightness = 255
      @frame_count = 0
    end

    # Movies are not supported; the call returns at once.
    def play_movie(_filename); end

    def resize_screen(width, height)
      @base_width, @height = width.to_i, height.to_i
      @width = @base_width
      # Widescreen: keep the height, widen to the display's shape.
      @width = [(@height * @aspect / 2).round * 2, @base_width].max if @aspect
    end

    # The width the game asked for, before widening.
    def rgx_base_width; @base_width; end

    # Width over height of the display to fill, or nil for the game's own.
    def rgx_aspect=(aspect)
      @aspect = aspect
      resize_screen(@base_width, @height)
    end

    private

    def rgx_present
      RGX.debug_tick
      raise RGSSReset if RGX.reset_requested
      RGX.watch_map
      RGX.audio_update
      t, mask, vague = @mix || [-1, 0, 0]
      ok = RGX.present(RGX.build_scene, @width, @height, @brightness, @frame_rate,
                       true, t, mask, vague)
      exit unless ok
    end
  end
end

module Input
  BUTTONS = %i[DOWN LEFT RIGHT UP A B C X Y Z L R SHIFT CTRL ALT F5 F6 F7 F8 F9]
  BUTTONS.each { |b| const_set(b, b) }
  @held = Hash.new(0)

  class << self
    def update
      BUTTONS.each { |b| @held[b] = RGX.pressed(b.to_s) ? @held[b] + 1 : 0 }
    end

    def press?(b); @held[b] > 0; end
    def trigger?(b); @held[b] == 1; end

    def repeat?(b)
      n = @held[b]
      n == 1 || (n >= 24 && (n - 24) % 6 == 0)
    end

    def dir4
      return 2 if press?(:DOWN)
      return 4 if press?(:LEFT)
      return 6 if press?(:RIGHT)
      return 8 if press?(:UP)
      0
    end

    def dir8
      v = (press?(:DOWN) ? 1 : 0) - (press?(:UP) ? 1 : 0)
      h = (press?(:RIGHT) ? 1 : 0) - (press?(:LEFT) ? 1 : 0)
      return 0 if v == 0 && h == 0
      5 + h - 3 * v
    end
  end
end

# Channels: 0 music, 1 background sound, 2 music effect, 3 sound effect.
module Audio
  class << self
    def setup_midi; end

    def bgm_play(file, volume = 100, pitch = 100, pos = 0)
      RGX.audio_play(0, file, volume, pitch, pos || 0)
    end

    def bgm_stop; RGX.audio_stop(0); end
    def bgm_fade(time); RGX.audio_fade(0, time); end
    def bgm_pos; RGX.audio_pos(0); end

    def bgs_play(file, volume = 100, pitch = 100, pos = 0)
      RGX.audio_play(1, file, volume, pitch, pos || 0)
    end

    def bgs_stop; RGX.audio_stop(1); end
    def bgs_fade(time); RGX.audio_fade(1, time); end
    def bgs_pos; RGX.audio_pos(1); end

    def me_play(file, volume = 100, pitch = 100)
      RGX.audio_play(2, file, volume, pitch, 0)
    end

    def me_stop; RGX.audio_stop(2); end
    def me_fade(time); RGX.audio_fade(2, time); end

    def se_play(file, volume = 100, pitch = 100)
      RGX.audio_play(3, file, volume, pitch, 0)
    end

    def se_stop; RGX.audio_stop(3); end
  end
end

module Kernel
  def rgss_main
    RGX.install_hooks
    begin
      yield
    rescue RGSSReset
      RGX.reset_graphics
      GC.start
      retry
    end
  end

  def rgss_stop
    loop { Graphics.update }
  end

  def load_data(filename)
    data = RGX.read_file(filename)
    raise Errno::ENOENT, filename unless data
    Marshal.load(data)
  end

  def save_data(obj, filename)
    File.open(filename, "wb") { |f| Marshal.dump(obj, f) }
  end

  def msgbox(*args)
    RGX.log("msgbox: " + args.join)
  end

  def msgbox_p(*args)
    RGX.log("msgbox: " + args.map(&:inspect).join("\n"))
  end
end
