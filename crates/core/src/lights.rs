//! Per-map light files and the map geometry that casts shadows.
//!
//! A mod provides `Lights/MapNNN.toml` (NNN is the map id, three digits or
//! more). Every key is optional:
//!
//! ```toml
//! # Map-wide settings.
//! ambient = "#283048"     # colour of unlit areas ("#rrggbb" or [r, g, b])
//! darkness = 0.75         # 0 leaves the map as drawn, 1 is black outside lights
//! glow = 0.35             # luminous haze around bright lights, 0 = none
//! shadows = false         # whether lights cast shadows unless they say otherwise
//! occluders = "walls"     # what casts shadows: "walls", "impassable" or "none"
//! shadow_length = 0.5     # how far shadows reach (wall height / light height);
//!                         # 1 or more gives full line-of-sight shadows
//! bounce = 0.5            # 0..1, light spilling off lit surfaces onto their surroundings
//! bloom = 0.3             # 0..1, glow around very bright pixels
//! relief = 0.3            # 0..1, surface relief under raking light
//! contact = 0.35          # 0..1, soft shadow where floors meet walls
//! exposure = 1.0          # 0..4, multiplies all light
//! saturation = 1.0        # 0..4, colour grade of the lit map; 1 leaves it unchanged
//! contrast = 1.0          # 0..4
//! character_shadows = true  # the player and events showing a solid character throw
//!                         # soft contact shadows under their feet from lights
//!                         # that cast shadows
//! overlays = "replace"    # what happens to the game's own full-screen fog planes
//!                         # while this file darkens the map: "replace" drops
//!                         # painted darkness and light rays and lights mist like
//!                         # the map; "keep" leaves them as the game draws them
//!
//! # The sky: what shines through windows, and over the whole map outdoors.
//! [sky]
//! color = "#fff4e0"
//! intensity = 1.0         # 0 = no sky light (a moonless night, underground)
//! direction = 105         # degrees the light travels on screen; 90 = straight down
//! outdoor = false         # true: the sun or moon lights the whole map
//! shadows = true          # whether the outdoor sun casts shadows
//!
//! [[light]]
//! id = "hall torch"       # stable name; defaults to "light1", "light2", ...
//! x = 12                  # map tile, the centre of tile (12, 8); fractions allowed
//! y = 8
//! radius = 4.5            # tiles
//! color = "#ffb060"
//! intensity = 1.0         # brightness at the centre; above 1 over-exposes
//! falloff = 1.0           # 1 smooth, higher is tighter, lower is flatter
//! flicker = 0.3           # 0..1, fire-like unsteadiness
//! pulse = 0.0             # 0..1, slow breathing of brightness
//! pulse_period = 120      # frames per breath
//! cone = { direction = 90, spread = 70, softness = 20 }  # degrees; 0 = right, 90 = down
//! shadows = true          # overrides the map-wide default
//! size = 0.2              # tiles; the source's size, larger gives softer shadows
//! follow = "player"       # or an event id (follow = 5): moves with it
//! offset = [0, -8]        # pixels added to the position
//! switch = 12             # only on while this game switch is ON
//! height = 1.0            # tiles above the floor (relief shading)
//! # Draws a character graphic at the light so it has a visible source; feet
//! # at the light's tile. index 0..7 (default 0), direction 2/4/6/8 (default 2),
//! # animate (default true) cycles the three patterns.
//! sprite = { name = "!Flame", index = 0, direction = 2, animate = true }
//!
//! # A hand-made shaft: parallel rays from a sill centred on x, y travelling
//! # in cone.direction for radius tiles, like light through a window.
//! [[light]]
//! x = 5
//! y = 3.5
//! radius = 5
//! cone = { direction = 100, spread = 0, softness = 0 }
//! shaft = { width = 1, glass = 1, rise = 0, spread = 0.12 }  # tiles; spread per tile travelled
//!
//! # Every event currently showing this character graphic gets a light that
//! # follows it (torches, braziers, glowing creatures). Takes the same
//! # settings as [[light]] except x, y, follow and shaft.
//! [[graphic]]
//! name = "!Flame"         # character file name, as in the event's graphic
//! index = 6               # optional: only this character within the file
//! radius = 4
//! color = "#ff9a40"
//! flicker = 0.35
//!
//! # Life on the map, mostly for outdoor maps. Every key is optional; left
//! # out, an outdoor map ([sky] outdoor = true) gets the defaults shown and
//! # an indoor map gets none of it.
//! [ambience]
//! wind = 0.5              # 0..1, how strongly foliage sways (0 = still)
//! blend_ground = true     # soft, ragged borders between floor materials
//!                         # (grass into dirt, dirt into stone) instead of
//!                         # the square tile edges
//! clouds = 0.35           # 0..1, shadows of clouds drifting over the map
//!                         # (by day; none at night)
//! leaves = 0.5            # 0..1, leaves falling from tree crowns
//! motes = "none"          # "pollen" (sunlit specks in the air), "fireflies",
//!                         # "auto" (pollen by day, fireflies at night) or
//!                         # "none"; none unless asked for
//! water = true            # glints of light on water
//!
//! # Fog hanging in the air, in layers at different heights, lit by the
//! # map's lights: it glows around lamps, is dark in shadow and shows the
//! # beams of windows and the sun. Off unless `density` is above 0.
//! [fog]
//! density = 0.4           # 0..1, how thick it is
//! color = "#b8c0cc"       # its colour in full light
//! scale = 1.0             # size of the billows (2 = twice as large)
//! speed = 1.0             # how fast it drifts, with the wind
//! height = 1.0            # how high the layers reach, in tiles
//! glow = 1.0              # how much it catches light from the map's lights
//!
//! # A window in a wall: the engine draws it and sky light falls through it.
//! [[window]]
//! id = "east"             # defaults to "window1", "window2", ...
//! x = 7                   # tile of the window's bottom-left corner on the wall face
//! y = 2
//! width = 1               # tiles
//! height = 2
//! style = "arched"        # "arched", "square", "slit", "round", or "none" when
//!                         # the map's own art already shows a window there
//! drop = 1                # tiles between the window's bottom edge and the floor:
//!                         # the wall below it and any furniture standing against
//!                         # that wall. Nothing in the drop is lit directly, and
//!                         # the light lands half a tile further into the room
//!                         # for every tile of drop
//! length = 5              # how many tiles into the room the light reaches
//! direction = 100         # degrees; defaults to the sky's
//! color = "#c0d8ff"       # defaults to the sky's
//! intensity = 1.0         # multiplies the sky's
//! shadows = true          # overrides the map-wide default
//! switch = 12             # only lit while this game switch is ON
//! ```

use toml_edit::{value, Array, DocumentMut, InlineTable, Item, Table, Value};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Occluders {
    /// Wall tiles (VX Ace autotile groups A3 and A4).
    Walls,
    /// Tiles that cannot be entered from any side.
    Impassable,
    None,
}

impl Occluders {
    pub fn name(self) -> &'static str {
        match self {
            Occluders::Walls => "walls",
            Occluders::Impassable => "impassable",
            Occluders::None => "none",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Follow {
    None,
    Player,
    Event(u32),
}

/// A spotlight's shape, in degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cone {
    /// 0 points right, 90 down, 180 left, 270 up.
    pub direction: f32,
    /// Full angle between the edges.
    pub spread: f32,
    /// Width of the soft edge.
    pub softness: f32,
}

/// A light entering through an opening (a window) instead of shining from
/// a point: parallel rays that start along a sill centred on the light's
/// position and travel in `cone.direction` for `radius` tiles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shaft {
    /// Width of the opening in tiles.
    pub width: f32,
    /// Height in tiles of the pane that glows.
    pub glass: f32,
    /// Tiles of wall between the sill (where the floor starts) and the
    /// pane's bottom edge. The beam lands half as far past the sill.
    pub rise: f32,
    /// How much the beam widens per tile travelled.
    pub spread: f32,
}

/// A character graphic the engine draws at a light so it has a visible
/// source (a torch, a candle). Drawn like an event: one cell of the sheet,
/// feet at the light's tile.
#[derive(Clone, Debug, PartialEq)]
pub struct Fixture {
    /// Character file name (`Graphics/Characters/<name>`).
    pub name: String,
    /// Which of the eight characters in the file (0 for `$` single sheets).
    pub index: u32,
    /// The row: 2 down, 4 left, 6 right, 8 up.
    pub direction: u32,
    /// Cycle through the three patterns (flames) instead of showing the middle one.
    pub animate: bool,
}

/// How a window is drawn on its wall.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowStyle {
    Arched,
    Square,
    Slit,
    Round,
    /// Nothing is drawn: the map's own art already shows a window there.
    None,
}

impl WindowStyle {
    pub const ALL: [WindowStyle; 5] =
        [WindowStyle::Arched, WindowStyle::Square, WindowStyle::Slit, WindowStyle::Round, WindowStyle::None];

    pub fn name(self) -> &'static str {
        match self {
            WindowStyle::Arched => "arched",
            WindowStyle::Square => "square",
            WindowStyle::Slit => "slit",
            WindowStyle::Round => "round",
            WindowStyle::None => "none",
        }
    }

    pub fn from_name(s: &str) -> Option<WindowStyle> {
        WindowStyle::ALL.into_iter().find(|w| w.name() == s)
    }
}

/// A window in a wall: the engine draws it (unless `style` is none) and
/// light from the map's sky falls through it onto the floor.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowDef {
    pub id: String,
    /// Tile of the window's bottom-left corner on the wall face; fractions allowed.
    pub x: f32,
    pub y: f32,
    /// Size of the window in tiles.
    pub width: f32,
    pub height: f32,
    pub style: WindowStyle,
    /// Tiles from the window's bottom edge down to where the floor starts:
    /// the wall face below the window and whatever stands against it. That
    /// stretch gets no direct light, and the patch of light on the floor
    /// starts half a tile past it for every tile of drop.
    pub drop: f32,
    /// How many tiles into the room the light reaches.
    pub length: f32,
    /// Degrees the light travels in (90 = straight down the screen); None uses the sky's.
    pub direction: Option<f32>,
    /// None uses the sky's colour.
    pub color: Option<[u8; 3]>,
    /// Multiplies the sky's intensity.
    pub intensity: f32,
    pub shadows: Option<bool>,
    pub switch: Option<u32>,
}

impl Default for WindowDef {
    fn default() -> WindowDef {
        WindowDef {
            id: String::new(),
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
            style: WindowStyle::Arched,
            drop: 0.0,
            length: 5.0,
            direction: None,
            color: None,
            intensity: 1.0,
            shadows: None,
            switch: None,
        }
    }
}

impl WindowDef {
    /// The light that falls through this window under `sky`: a shaft whose
    /// sill sits at the bottom of the wall below the window.
    pub fn light(&self, sky: &Sky) -> LightDef {
        // The sill's centre as a tile position: `x`/`y` name tiles by their
        // centres, so the bottom edge of tile row y is y + 0.5.
        let sill_y = self.y + 0.5 + self.drop;
        LightDef {
            id: format!("window:{}", self.id),
            x: self.x + (self.width - 1.0) / 2.0,
            y: sill_y,
            radius: self.length,
            color: self.color.unwrap_or(sky.color),
            intensity: self.intensity * sky.intensity,
            falloff: 0.6,
            cone: Some(Cone { direction: self.direction.unwrap_or(sky.direction), spread: 0.0, softness: 0.0 }),
            shadows: self.shadows,
            size: 0.5,
            height: 3.0,
            shaft: Some(Shaft { width: self.width * 0.75, glass: self.height, rise: self.drop, spread: 0.12 }),
            switch: self.switch,
            ..Default::default()
        }
    }
}

/// The sky above the map: what shines through windows, and over the whole
/// map when it is outdoors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sky {
    pub color: [u8; 3],
    /// 0 = no sky light at all (a moonless night, underground).
    pub intensity: f32,
    /// Degrees the light travels in on screen: 90 is straight down, less
    /// leans right, more leans left.
    pub direction: f32,
    /// The map is under the open sky: the sun or moon lights all of it and
    /// occluders cast long parallel shadows.
    pub outdoor: bool,
    /// Whether the outdoor sun casts shadows.
    pub shadows: bool,
}

impl Default for Sky {
    fn default() -> Sky {
        Sky { color: [255, 244, 224], intensity: 1.0, direction: 105.0, outdoor: false, shadows: true }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LightDef {
    pub id: String,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub color: [u8; 3],
    pub intensity: f32,
    pub falloff: f32,
    pub flicker: f32,
    pub pulse: f32,
    pub pulse_period: f32,
    pub cone: Option<Cone>,
    /// None uses the file's default.
    pub shadows: Option<bool>,
    pub size: f32,
    pub follow: Follow,
    pub offset: [f32; 2],
    pub switch: Option<u32>,
    /// Height of the source above the floor in tiles (relief shading).
    pub height: f32,
    /// Set for light through an opening; `cone.direction` is where it travels.
    pub shaft: Option<Shaft>,
    /// A graphic drawn at the light so it has a visible source.
    pub sprite: Option<Fixture>,
}

impl Default for LightDef {
    fn default() -> LightDef {
        LightDef {
            id: String::new(),
            x: 0.0,
            y: 0.0,
            radius: 3.0,
            color: [255, 255, 255],
            intensity: 1.0,
            falloff: 1.0,
            flicker: 0.0,
            pulse: 0.0,
            pulse_period: 120.0,
            cone: None,
            shadows: None,
            size: 0.2,
            follow: Follow::None,
            offset: [0.0, 0.0],
            switch: None,
            height: 1.0,
            shaft: None,
            sprite: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LightFile {
    pub ambient: [u8; 3],
    pub darkness: f32,
    pub glow: f32,
    pub shadows: bool,
    pub occluders: Occluders,
    pub shadow_length: f32,
    pub lights: Vec<LightDef>,
    pub graphics: Vec<GraphicLight>,
    pub sky: Sky,
    pub windows: Vec<WindowDef>,
    /// Indirect light bouncing off lit surfaces, 0..1.
    pub bounce: f32,
    /// Bloom around very bright pixels, 0..1.
    pub bloom: f32,
    /// Surface relief under raking light, 0..1.
    pub relief: f32,
    /// Contact shadows where floors meet walls, 0..1.
    pub contact: f32,
    /// Brightness multiplier for all light.
    pub exposure: f32,
    /// Colour grade of the lit map; 1 leaves it unchanged.
    pub saturation: f32,
    pub contrast: f32,
    /// Characters cast shadows from lights that cast shadows.
    pub character_shadows: bool,
    /// Leave the game's own overlay planes (painted darkness, light rays,
    /// mist) as the game draws them instead of letting the lighting take over.
    pub keep_overlays: bool,
    /// Wind, ground blending, clouds and motes; see [`Ambience`].
    pub ambience: Ambience,
    /// Fog in the air; see [`Fog`].
    pub fog: Fog,
}

/// The `[fog]` section: layered fog lit by the map's lights.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fog {
    /// 0..1; 0 is no fog.
    pub density: f32,
    pub color: [u8; 3],
    /// Size of the billows; 1 is the default.
    pub scale: f32,
    /// Drift speed; 1 is the default.
    pub speed: f32,
    /// How high the top layer is, in tiles.
    pub height: f32,
    /// How much light the fog catches from the map's lights.
    pub glow: f32,
}

impl Default for Fog {
    fn default() -> Fog {
        Fog { density: 0.0, color: [0xb8, 0xc0, 0xcc], scale: 1.0, speed: 1.0, height: 1.0, glow: 1.0 }
    }
}

impl Fog {
    pub fn on(&self) -> bool {
        self.density > 0.0
    }
}

fn fog_settings(item: &Item, f: &mut Fog, errors: &mut Vec<String>) {
    let Some(t) = item.as_table_like() else {
        errors.push("fog: expected a [fog] section".into());
        return;
    };
    let at = "fog: ";
    unknown_keys(t, FOG_KEYS, errors, at);
    if let Some(c) = read_color(t, "color", errors, at) {
        f.color = c;
    }
    num(t, "density", &mut f.density, errors, at);
    num(t, "scale", &mut f.scale, errors, at);
    num(t, "speed", &mut f.speed, errors, at);
    num(t, "height", &mut f.height, errors, at);
    num(t, "glow", &mut f.glow, errors, at);
    f.density = f.density.clamp(0.0, 1.0);
    f.scale = f.scale.clamp(0.1, 10.0);
    f.speed = f.speed.clamp(0.0, 10.0);
    f.height = f.height.clamp(0.0, 4.0);
    f.glow = f.glow.clamp(0.0, 4.0);
}

/// What floats in the air.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motes {
    /// Pollen by day, fireflies at night.
    Auto,
    None,
    Pollen,
    Fireflies,
}

impl Motes {
    pub fn name(self) -> &'static str {
        match self {
            Motes::Auto => "auto",
            Motes::None => "none",
            Motes::Pollen => "pollen",
            Motes::Fireflies => "fireflies",
        }
    }

    pub fn from_name(s: &str) -> Option<Motes> {
        [Motes::Auto, Motes::None, Motes::Pollen, Motes::Fireflies].into_iter().find(|m| m.name() == s)
    }
}

/// The `[ambience]` section as written: each setting is `None` when the
/// file leaves it out, so it follows the map (see [`Ambience::resolve`]).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Ambience {
    pub wind: Option<f32>,
    pub blend_ground: Option<bool>,
    pub clouds: Option<f32>,
    pub motes: Option<Motes>,
    pub water: Option<bool>,
    pub leaves: Option<f32>,
}

/// The ambience a map ends up with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AmbienceOn {
    /// 0..1.
    pub wind: f32,
    pub blend_ground: bool,
    /// 0..1.
    pub clouds: f32,
    /// Pollen or fireflies or none: `Auto` is resolved from the sky.
    pub motes: Motes,
    pub water: bool,
    /// 0..1: leaves falling from tree crowns.
    pub leaves: f32,
}

impl Ambience {
    /// Fills in what the file leaves out: an outdoor map gets wind,
    /// blended ground, glinting water, falling leaves and clouds by day; an
    /// indoor map none of it. Motes only when the file asks: "auto" means
    /// pollen by day and fireflies at night.
    pub fn resolve(&self, sky: &Sky) -> AmbienceOn {
        let out = sky.outdoor;
        // A dim sky is night (or deep shade): no cloud shadows to see.
        let day = sky.intensity >= 0.55;
        let motes = match self.motes.unwrap_or(Motes::None) {
            Motes::Auto if day => Motes::Pollen,
            Motes::Auto => Motes::Fireflies,
            m => m,
        };
        AmbienceOn {
            wind: self.wind.unwrap_or(if out { 0.5 } else { 0.0 }).clamp(0.0, 1.0),
            blend_ground: self.blend_ground.unwrap_or(out),
            clouds: self.clouds.unwrap_or(if out && day { 0.35 } else { 0.0 }).clamp(0.0, 1.0),
            motes,
            water: self.water.unwrap_or(out),
            leaves: self.leaves.unwrap_or(if out { 0.5 } else { 0.0 }).clamp(0.0, 1.0),
        }
    }
}

fn ambience_settings(item: &Item, a: &mut Ambience, errors: &mut Vec<String>) {
    let Some(t) = item.as_table_like() else {
        errors.push("ambience: expected an [ambience] section".into());
        return;
    };
    let at = "ambience: ";
    unknown_keys(t, AMBIENCE_KEYS, errors, at);
    for (key, out) in [("wind", &mut a.wind), ("clouds", &mut a.clouds), ("leaves", &mut a.leaves)] {
        if t.get(key).is_some() {
            let mut v = 0.0;
            num(t, key, &mut v, errors, at);
            *out = Some(v.clamp(0.0, 1.0));
        }
    }
    for (key, out) in [("blend_ground", &mut a.blend_ground), ("water", &mut a.water)] {
        if let Some(b) = boolean(t, key, errors, at) {
            *out = Some(b);
        }
    }
    if let Some(item) = t.get("motes") {
        match item.as_str().and_then(Motes::from_name) {
            Some(m) => a.motes = Some(m),
            None => errors.push(format!("{at}motes: expected \"auto\", \"pollen\", \"fireflies\" or \"none\"")),
        }
    }
}

/// A light for every event showing a character graphic.
#[derive(Clone, Debug, PartialEq)]
pub struct GraphicLight {
    pub name: String,
    pub index: Option<u32>,
    /// Its position and `follow` are unused.
    pub light: LightDef,
}

impl Default for LightFile {
    fn default() -> LightFile {
        LightFile {
            ambient: [255, 255, 255],
            darkness: 0.0,
            glow: 0.35,
            shadows: false,
            occluders: Occluders::Walls,
            shadow_length: 0.5,
            lights: Vec::new(),
            graphics: Vec::new(),
            sky: Sky::default(),
            windows: Vec::new(),
            bounce: 0.5,
            bloom: 0.3,
            relief: 0.3,
            contact: 0.35,
            exposure: 1.0,
            saturation: 1.0,
            contrast: 1.0,
            character_shadows: true,
            keep_overlays: false,
            ambience: Ambience::default(),
            fog: Fog::default(),
        }
    }
}

/// Reads `"#rrggbb"`, `"rrggbb"` or `[r, g, b]`.
pub fn parse_color(v: &Value) -> Option<[u8; 3]> {
    match v {
        Value::String(s) => parse_hex(s.value()),
        Value::Array(a) if a.len() == 3 => {
            let mut c = [0u8; 3];
            for (i, x) in a.iter().enumerate() {
                c[i] = number(x)?.clamp(0.0, 255.0).round() as u8;
            }
            Some(c)
        }
        _ => None,
    }
}

pub fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 || !s.is_ascii() {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

pub fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

fn number(v: &Value) -> Option<f32> {
    match v {
        Value::Integer(i) => Some(*i.value() as f32),
        Value::Float(f) => Some(*f.value() as f32),
        _ => None,
    }
}

/// Gets key `key` as a number into `out`, or records an error.
fn num(t: &dyn toml_edit::TableLike, key: &str, out: &mut f32, errors: &mut Vec<String>, at: &str) {
    if let Some(item) = t.get(key) {
        match item.as_value().and_then(number) {
            Some(n) if n.is_finite() => *out = n,
            _ => errors.push(format!("{at}{key}: expected a number")),
        }
    }
}

fn boolean(t: &dyn toml_edit::TableLike, key: &str, errors: &mut Vec<String>, at: &str) -> Option<bool> {
    let item = t.get(key)?;
    match item.as_value() {
        Some(Value::Boolean(b)) => Some(*b.value()),
        Some(v) => match number(v) {
            Some(n) => Some(n != 0.0),
            None => {
                errors.push(format!("{at}{key}: expected true or false"));
                None
            }
        },
        None => None,
    }
}

const FILE_KEYS: &[&str] = &[
    "ambient", "darkness", "glow", "shadows", "occluders", "shadow_length", "bounce", "bloom", "relief", "contact",
    "exposure", "saturation", "contrast", "character_shadows", "overlays", "sky", "light", "graphic", "window",
    "ambience", "fog",
];
const FOG_KEYS: &[&str] = &["density", "color", "scale", "speed", "height", "glow"];
const AMBIENCE_KEYS: &[&str] = &["wind", "blend_ground", "clouds", "motes", "water", "leaves"];
const LIGHT_KEYS: &[&str] = &[
    "id", "x", "y", "radius", "color", "intensity", "falloff", "flicker", "pulse", "pulse_period", "cone",
    "shadows", "size", "follow", "offset", "switch", "height", "sprite", "shaft",
];
const GRAPHIC_KEYS: &[&str] = &[
    "id", "name", "index", "radius", "color", "intensity", "falloff", "flicker", "pulse", "pulse_period",
    "cone", "shadows", "size", "offset", "switch", "height", "sprite",
];
const SKY_KEYS: &[&str] = &["color", "intensity", "direction", "outdoor", "shadows"];
const WINDOW_KEYS: &[&str] = &[
    "id", "x", "y", "width", "height", "style", "drop", "length", "direction", "color", "intensity", "shadows",
    "switch",
];
const SPRITE_KEYS: &[&str] = &["name", "index", "direction", "animate"];
const SHAFT_KEYS: &[&str] = &["width", "glass", "rise", "spread"];

/// Map-wide numbers and the range each is clamped to.
const FILE_NUMBERS: &[(&str, f32, f32)] = &[
    ("bounce", 0.0, 1.0),
    ("bloom", 0.0, 1.0),
    ("relief", 0.0, 1.0),
    ("contact", 0.0, 1.0),
    ("exposure", 0.0, 4.0),
    ("saturation", 0.0, 4.0),
    ("contrast", 0.0, 4.0),
];

fn file_number<'a>(f: &'a mut LightFile, key: &str) -> &'a mut f32 {
    match key {
        "bounce" => &mut f.bounce,
        "bloom" => &mut f.bloom,
        "relief" => &mut f.relief,
        "contact" => &mut f.contact,
        "exposure" => &mut f.exposure,
        "saturation" => &mut f.saturation,
        _ => &mut f.contrast,
    }
}

fn unknown_keys(t: &dyn toml_edit::TableLike, keys: &[&str], errors: &mut Vec<String>, at: &str) {
    for (key, _) in t.iter() {
        if !keys.contains(&key) {
            errors.push(format!("{at}unknown setting {key:?}"));
        }
    }
}

fn read_id(t: &dyn toml_edit::TableLike, out: &mut String, errors: &mut Vec<String>, at: &str) {
    match t.get("id").and_then(|v| v.as_value()) {
        None => {}
        Some(Value::String(s)) => *out = s.value().clone(),
        Some(Value::Integer(n)) => *out = n.value().to_string(),
        Some(_) => errors.push(format!("{at}id: expected text")),
    }
}

fn read_color(t: &dyn toml_edit::TableLike, key: &str, errors: &mut Vec<String>, at: &str) -> Option<[u8; 3]> {
    let item = t.get(key)?;
    let c = item.as_value().and_then(parse_color);
    if c.is_none() {
        errors.push(format!("{at}{key}: expected \"#rrggbb\" or [r, g, b]"));
    }
    c
}

fn read_switch(t: &dyn toml_edit::TableLike, errors: &mut Vec<String>, at: &str) -> Option<u32> {
    match t.get("switch")?.as_integer() {
        Some(n) if n > 0 && n <= u32::MAX as i64 => Some(n as u32),
        _ => {
            errors.push(format!("{at}switch: expected a switch number"));
            None
        }
    }
}

/// Reads `sprite = { name = .., index = .., direction = .., animate = .. }`.
fn read_sprite(item: &Item, errors: &mut Vec<String>, at: &str) -> Option<Fixture> {
    let Some(t) = item.as_table_like() else {
        errors.push(format!("{at}sprite: expected {{ name = .., index = .. }}"));
        return None;
    };
    let Some(name) = t.get("name").and_then(|v| v.as_str()) else {
        errors.push(format!("{at}sprite: needs a name"));
        return None;
    };
    let at = format!("{at}sprite.");
    unknown_keys(t, SPRITE_KEYS, errors, &at);
    let mut s = Fixture { name: name.to_string(), index: 0, direction: 2, animate: true };
    if let Some(v) = t.get("index") {
        match v.as_integer() {
            Some(n) if (0..8).contains(&n) => s.index = n as u32,
            _ => errors.push(format!("{at}index: expected 0 to 7")),
        }
    }
    if let Some(v) = t.get("direction") {
        match v.as_integer() {
            Some(n) if [2, 4, 6, 8].contains(&n) => s.direction = n as u32,
            _ => errors.push(format!("{at}direction: expected 2, 4, 6 or 8")),
        }
    }
    if let Some(b) = boolean(t, "animate", errors, &at) {
        s.animate = b;
    }
    Some(s)
}

/// Reads `shaft = { width = .., glass = .., rise = .., spread = .. }`.
fn read_shaft(item: &Item, errors: &mut Vec<String>, at: &str) -> Option<Shaft> {
    let Some(t) = item.as_table_like() else {
        errors.push(format!("{at}shaft: expected {{ width = .., glass = .. }}"));
        return None;
    };
    let at = format!("{at}shaft.");
    unknown_keys(t, SHAFT_KEYS, errors, &at);
    let mut s = Shaft { width: 1.0, glass: 1.0, rise: 0.0, spread: 0.12 };
    num(t, "width", &mut s.width, errors, &at);
    num(t, "glass", &mut s.glass, errors, &at);
    num(t, "rise", &mut s.rise, errors, &at);
    num(t, "spread", &mut s.spread, errors, &at);
    s.width = s.width.max(0.0);
    s.glass = s.glass.max(0.0);
    s.rise = s.rise.max(0.0);
    s.spread = s.spread.max(0.0);
    Some(s)
}

/// Reads the settings of a [[light]] or [[graphic]] table into `l`.
fn light_settings(t: &Table, l: &mut LightDef, keys: &[&str], errors: &mut Vec<String>, at: &str) {
    unknown_keys(t, keys, errors, at);
    read_id(t, &mut l.id, errors, at);
    num(t, "x", &mut l.x, errors, at);
    num(t, "y", &mut l.y, errors, at);
    num(t, "radius", &mut l.radius, errors, at);
    num(t, "intensity", &mut l.intensity, errors, at);
    num(t, "falloff", &mut l.falloff, errors, at);
    num(t, "flicker", &mut l.flicker, errors, at);
    num(t, "pulse", &mut l.pulse, errors, at);
    num(t, "pulse_period", &mut l.pulse_period, errors, at);
    num(t, "size", &mut l.size, errors, at);
    num(t, "height", &mut l.height, errors, at);
    l.radius = l.radius.max(0.0);
    l.flicker = l.flicker.clamp(0.0, 1.0);
    l.pulse = l.pulse.clamp(0.0, 1.0);
    l.pulse_period = l.pulse_period.max(1.0);
    l.height = l.height.max(0.0);
    if let Some(c) = read_color(t, "color", errors, at) {
        l.color = c;
    }
    l.shadows = boolean(t, "shadows", errors, at);
    if let Some(item) = t.get("cone") {
        match item.as_table_like() {
            Some(c) => {
                let mut cone = Cone { direction: 90.0, spread: 60.0, softness: 15.0 };
                num(c, "direction", &mut cone.direction, errors, &format!("{at}cone."));
                num(c, "spread", &mut cone.spread, errors, &format!("{at}cone."));
                num(c, "softness", &mut cone.softness, errors, &format!("{at}cone."));
                l.cone = Some(cone);
            }
            None => errors.push(format!("{at}cone: expected {{ direction = .., spread = .. }}")),
        }
    }
    if let Some(item) = t.get("follow") {
        match item.as_value() {
            Some(Value::String(s)) if s.value() == "player" => l.follow = Follow::Player,
            Some(Value::Integer(n)) if *n.value() > 0 => l.follow = Follow::Event(*n.value() as u32),
            _ => errors.push(format!("{at}follow: expected \"player\" or an event id")),
        }
    }
    if let Some(item) = t.get("offset") {
        match item.as_array().filter(|a| a.len() == 2) {
            Some(a) => match (a.get(0).and_then(number), a.get(1).and_then(number)) {
                (Some(x), Some(y)) => l.offset = [x, y],
                _ => errors.push(format!("{at}offset: expected [x, y]")),
            },
            None => errors.push(format!("{at}offset: expected [x, y]")),
        }
    }
    l.switch = read_switch(t, errors, at);
    if let Some(item) = t.get("sprite") {
        l.sprite = read_sprite(item, errors, at);
    }
    if keys.contains(&"shaft") {
        if let Some(item) = t.get("shaft") {
            l.shaft = read_shaft(item, errors, at);
        }
    }
}

/// Reads the `[sky]` table into `sky`.
fn sky_settings(item: &Item, sky: &mut Sky, errors: &mut Vec<String>) {
    let Some(t) = item.as_table_like() else {
        errors.push("sky: expected a [sky] section".into());
        return;
    };
    let at = "sky: ";
    unknown_keys(t, SKY_KEYS, errors, at);
    if let Some(c) = read_color(t, "color", errors, at) {
        sky.color = c;
    }
    num(t, "intensity", &mut sky.intensity, errors, at);
    sky.intensity = sky.intensity.max(0.0);
    num(t, "direction", &mut sky.direction, errors, at);
    if let Some(b) = boolean(t, "outdoor", errors, at) {
        sky.outdoor = b;
    }
    if let Some(b) = boolean(t, "shadows", errors, at) {
        sky.shadows = b;
    }
}

/// Reads one [[window]] table; None when it lacks a position.
fn window_settings(t: &Table, i: usize, errors: &mut Vec<String>) -> Option<WindowDef> {
    let at = format!("window {}: ", i + 1);
    if t.get("x").is_none() || t.get("y").is_none() {
        errors.push(format!("{at}needs x and y"));
        return None;
    }
    unknown_keys(t, WINDOW_KEYS, errors, &at);
    let mut w = WindowDef { id: format!("window{}", i + 1), ..Default::default() };
    read_id(t, &mut w.id, errors, &at);
    num(t, "x", &mut w.x, errors, &at);
    num(t, "y", &mut w.y, errors, &at);
    num(t, "width", &mut w.width, errors, &at);
    num(t, "height", &mut w.height, errors, &at);
    num(t, "drop", &mut w.drop, errors, &at);
    num(t, "length", &mut w.length, errors, &at);
    num(t, "intensity", &mut w.intensity, errors, &at);
    // At least a quarter tile (8 pixels) so the art has room for a frame.
    w.width = w.width.max(0.25);
    w.height = w.height.max(0.25);
    w.drop = w.drop.max(0.0);
    w.length = w.length.max(0.0);
    w.intensity = w.intensity.max(0.0);
    if let Some(item) = t.get("direction") {
        match item.as_value().and_then(number) {
            Some(n) if n.is_finite() => w.direction = Some(n),
            _ => errors.push(format!("{at}direction: expected a number")),
        }
    }
    w.color = read_color(t, "color", errors, &at);
    if let Some(item) = t.get("style") {
        match item.as_str().and_then(WindowStyle::from_name) {
            Some(s) => w.style = s,
            None => errors.push(format!("{at}style: expected \"arched\", \"square\", \"slit\", \"round\" or \"none\"")),
        }
    }
    w.shadows = boolean(t, "shadows", errors, &at);
    w.switch = read_switch(t, errors, &at);
    Some(w)
}

/// The `[[key]]` sections of the file (a single `[key]` counts as one).
fn sections<'a>(root: &'a Table, key: &str, errors: &mut Vec<String>) -> Vec<&'a Table> {
    match root.get(key) {
        None => Vec::new(),
        Some(Item::ArrayOfTables(a)) => a.iter().collect(),
        Some(Item::Table(t)) => vec![t],
        Some(_) => {
            errors.push(format!("{key}: expected [[{key}]] sections"));
            Vec::new()
        }
    }
}

/// Parses a light file. Returns the file and a list of problems with
/// individual entries (which are skipped or left at their defaults), or an
/// error when the text is not TOML at all.
pub fn parse(text: &str) -> Result<(LightFile, Vec<String>), String> {
    let doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| e.to_string())?;
    let mut f = LightFile::default();
    let mut errors = Vec::new();
    let root = doc.as_table();
    unknown_keys(root, FILE_KEYS, &mut errors, "");
    if let Some(c) = read_color(root, "ambient", &mut errors, "") {
        f.ambient = c;
    }
    num(root, "darkness", &mut f.darkness, &mut errors, "");
    f.darkness = f.darkness.clamp(0.0, 1.0);
    num(root, "glow", &mut f.glow, &mut errors, "");
    num(root, "shadow_length", &mut f.shadow_length, &mut errors, "");
    for &(key, lo, hi) in FILE_NUMBERS {
        let out = file_number(&mut f, key);
        num(root, key, out, &mut errors, "");
        *out = out.clamp(lo, hi);
    }
    if let Some(b) = boolean(root, "shadows", &mut errors, "") {
        f.shadows = b;
    }
    if let Some(b) = boolean(root, "character_shadows", &mut errors, "") {
        f.character_shadows = b;
    }
    if let Some(item) = root.get("overlays") {
        match item.as_str() {
            Some("replace") => f.keep_overlays = false,
            Some("keep") => f.keep_overlays = true,
            _ => errors.push("overlays: expected \"replace\" or \"keep\"".into()),
        }
    }
    if let Some(item) = root.get("occluders") {
        f.occluders = match item.as_str() {
            Some("walls") => Occluders::Walls,
            Some("impassable") => Occluders::Impassable,
            Some("none") => Occluders::None,
            _ => {
                errors.push("occluders: expected \"walls\", \"impassable\" or \"none\"".into());
                f.occluders
            }
        };
    }
    if let Some(item) = root.get("sky") {
        sky_settings(item, &mut f.sky, &mut errors);
    }
    if let Some(item) = root.get("ambience") {
        ambience_settings(item, &mut f.ambience, &mut errors);
    }
    if let Some(item) = root.get("fog") {
        fog_settings(item, &mut f.fog, &mut errors);
    }
    for (i, t) in sections(root, "light", &mut errors).into_iter().enumerate() {
        let at = format!("light {}: ", i + 1);
        let mut l = LightDef { id: format!("light{}", i + 1), ..Default::default() };
        if t.get("follow").is_none() && (t.get("x").is_none() || t.get("y").is_none()) {
            errors.push(format!("{at}needs x and y (or follow)"));
            continue;
        }
        light_settings(t, &mut l, LIGHT_KEYS, &mut errors, &at);
        f.lights.push(l);
    }
    for (i, t) in sections(root, "graphic", &mut errors).into_iter().enumerate() {
        let at = format!("graphic {}: ", i + 1);
        let Some(name) = t.get("name").and_then(|v| v.as_str()) else {
            errors.push(format!("{at}needs a name"));
            continue;
        };
        let index = match t.get("index") {
            None => None,
            Some(v) => match v.as_integer() {
                Some(n) if (0..8).contains(&n) => Some(n as u32),
                _ => {
                    errors.push(format!("{at}index: expected 0 to 7"));
                    None
                }
            },
        };
        let mut l = LightDef { id: format!("graphic{}", i + 1), ..Default::default() };
        light_settings(t, &mut l, GRAPHIC_KEYS, &mut errors, &at);
        f.graphics.push(GraphicLight { name: name.to_string(), index, light: l });
    }
    for (i, t) in sections(root, "window", &mut errors).into_iter().enumerate() {
        if let Some(w) = window_settings(t, i, &mut errors) {
            f.windows.push(w);
        }
    }
    Ok((f, errors))
}

fn float(x: f32) -> Value {
    // Whole numbers are written without a fraction, others rounded to what
    // the file format needs.
    if x.fract() == 0.0 && x.abs() < 1e9 {
        Value::from(x as i64)
    } else {
        Value::from(((x as f64) * 1000.0).round() / 1000.0)
    }
}

/// The settings of one light as a table, leaving out defaults. `positioned`
/// is false for [[graphic]] lights, which have no position or shaft.
fn light_table(l: &LightDef, default_id: &str, positioned: bool) -> Table {
    let ld = LightDef::default();
    let mut t = Table::new();
    if l.id != default_id {
        t["id"] = value(l.id.clone());
    }
    if positioned {
        t["x"] = Item::Value(float(l.x));
        t["y"] = Item::Value(float(l.y));
    }
    t["radius"] = Item::Value(float(l.radius));
    if l.color != ld.color {
        t["color"] = value(hex(l.color));
    }
    for (key, v, dv) in [
        ("intensity", l.intensity, ld.intensity),
        ("falloff", l.falloff, ld.falloff),
        ("flicker", l.flicker, ld.flicker),
        ("pulse", l.pulse, ld.pulse),
        ("pulse_period", l.pulse_period, ld.pulse_period),
        ("size", l.size, ld.size),
        ("height", l.height, ld.height),
    ] {
        if v != dv {
            t[key] = Item::Value(float(v));
        }
    }
    if let Some(c) = l.cone {
        let mut it = InlineTable::new();
        it.insert("direction", float(c.direction));
        it.insert("spread", float(c.spread));
        it.insert("softness", float(c.softness));
        t["cone"] = Item::Value(Value::InlineTable(it));
    }
    if let Some(b) = l.shadows {
        t["shadows"] = value(b);
    }
    match l.follow {
        Follow::None => {}
        Follow::Player => t["follow"] = value("player"),
        Follow::Event(id) => t["follow"] = value(id as i64),
    }
    if l.offset != ld.offset {
        let mut a = Array::new();
        a.push(float(l.offset[0]));
        a.push(float(l.offset[1]));
        t["offset"] = value(a);
    }
    if let Some(s) = l.switch {
        t["switch"] = value(s as i64);
    }
    if let Some(s) = &l.sprite {
        let mut it = InlineTable::new();
        it.insert("name", Value::from(s.name.clone()));
        if s.index != 0 {
            it.insert("index", Value::from(s.index as i64));
        }
        if s.direction != 2 {
            it.insert("direction", Value::from(s.direction as i64));
        }
        if !s.animate {
            it.insert("animate", Value::from(false));
        }
        t["sprite"] = Item::Value(Value::InlineTable(it));
    }
    if let (Some(s), true) = (l.shaft, positioned) {
        let mut it = InlineTable::new();
        it.insert("width", float(s.width));
        it.insert("glass", float(s.glass));
        it.insert("rise", float(s.rise));
        it.insert("spread", float(s.spread));
        t["shaft"] = Item::Value(Value::InlineTable(it));
    }
    t
}

/// The settings of one window as a table, leaving out defaults.
fn window_table(w: &WindowDef, default_id: &str) -> Table {
    let wd = WindowDef::default();
    let mut t = Table::new();
    if w.id != default_id {
        t["id"] = value(w.id.clone());
    }
    t["x"] = Item::Value(float(w.x));
    t["y"] = Item::Value(float(w.y));
    for (key, v, dv) in [("width", w.width, wd.width), ("height", w.height, wd.height)] {
        if v != dv {
            t[key] = Item::Value(float(v));
        }
    }
    if w.style != wd.style {
        t["style"] = value(w.style.name());
    }
    for (key, v, dv) in [("drop", w.drop, wd.drop), ("length", w.length, wd.length)] {
        if v != dv {
            t[key] = Item::Value(float(v));
        }
    }
    if let Some(d) = w.direction {
        t["direction"] = Item::Value(float(d));
    }
    if let Some(c) = w.color {
        t["color"] = value(hex(c));
    }
    if w.intensity != wd.intensity {
        t["intensity"] = Item::Value(float(w.intensity));
    }
    if let Some(b) = w.shadows {
        t["shadows"] = value(b);
    }
    if let Some(s) = w.switch {
        t["switch"] = value(s as i64);
    }
    t
}

/// Writes a light file. Settings at their defaults are left out.
pub fn write(f: &LightFile) -> String {
    let d = LightFile::default();
    let mut doc = DocumentMut::new();
    if f.ambient != d.ambient {
        doc["ambient"] = value(hex(f.ambient));
    }
    for (key, v, dv) in [
        ("darkness", f.darkness, d.darkness),
        ("glow", f.glow, d.glow),
        ("shadow_length", f.shadow_length, d.shadow_length),
    ] {
        if v != dv {
            doc[key] = Item::Value(float(v));
        }
    }
    if f.shadows != d.shadows {
        doc["shadows"] = value(f.shadows);
    }
    if f.occluders != d.occluders {
        doc["occluders"] = value(f.occluders.name());
    }
    for (key, v, dv) in [
        ("bounce", f.bounce, d.bounce),
        ("bloom", f.bloom, d.bloom),
        ("relief", f.relief, d.relief),
        ("contact", f.contact, d.contact),
        ("exposure", f.exposure, d.exposure),
        ("saturation", f.saturation, d.saturation),
        ("contrast", f.contrast, d.contrast),
    ] {
        if v != dv {
            doc[key] = Item::Value(float(v));
        }
    }
    if f.character_shadows != d.character_shadows {
        doc["character_shadows"] = value(f.character_shadows);
    }
    if f.keep_overlays {
        doc["overlays"] = value("keep");
    }
    let (s, ds) = (&f.sky, &d.sky);
    let mut sky = Table::new();
    if s.color != ds.color {
        sky["color"] = value(hex(s.color));
    }
    for (key, v, dv) in [("intensity", s.intensity, ds.intensity), ("direction", s.direction, ds.direction)] {
        if v != dv {
            sky[key] = Item::Value(float(v));
        }
    }
    for (key, v, dv) in [("outdoor", s.outdoor, ds.outdoor), ("shadows", s.shadows, ds.shadows)] {
        if v != dv {
            sky[key] = value(v);
        }
    }
    if !sky.is_empty() {
        doc["sky"] = Item::Table(sky);
    }
    let a = &f.ambience;
    let mut amb = Table::new();
    for (key, v) in [("wind", a.wind), ("clouds", a.clouds), ("leaves", a.leaves)] {
        if let Some(v) = v {
            amb[key] = Item::Value(float(v));
        }
    }
    if let Some(b) = a.blend_ground {
        amb["blend_ground"] = value(b);
    }
    if let Some(m) = a.motes {
        amb["motes"] = value(m.name());
    }
    if let Some(b) = a.water {
        amb["water"] = value(b);
    }
    if !amb.is_empty() {
        doc["ambience"] = Item::Table(amb);
    }
    let (fg, dfg) = (&f.fog, Fog::default());
    if fg.on() {
        let mut t = Table::new();
        t["density"] = Item::Value(float(fg.density));
        if fg.color != dfg.color {
            t["color"] = value(hex(fg.color));
        }
        for (key, v, dv) in [
            ("scale", fg.scale, dfg.scale),
            ("speed", fg.speed, dfg.speed),
            ("height", fg.height, dfg.height),
            ("glow", fg.glow, dfg.glow),
        ] {
            if v != dv {
                t[key] = Item::Value(float(v));
            }
        }
        doc["fog"] = Item::Table(t);
    }
    let mut list = toml_edit::ArrayOfTables::new();
    for (i, l) in f.lights.iter().enumerate() {
        list.push(light_table(l, &format!("light{}", i + 1), true));
    }
    if !list.is_empty() {
        doc["light"] = Item::ArrayOfTables(list);
    }
    let mut list = toml_edit::ArrayOfTables::new();
    for (i, g) in f.graphics.iter().enumerate() {
        let mut t = Table::new();
        t["name"] = value(g.name.clone());
        if let Some(n) = g.index {
            t["index"] = value(n as i64);
        }
        for (k, v) in light_table(&g.light, &format!("graphic{}", i + 1), false).iter() {
            t[k] = v.clone();
        }
        list.push(t);
    }
    if !list.is_empty() {
        doc["graphic"] = Item::ArrayOfTables(list);
    }
    let mut list = toml_edit::ArrayOfTables::new();
    for (i, w) in f.windows.iter().enumerate() {
        list.push(window_table(w, &format!("window{}", i + 1)));
    }
    if !list.is_empty() {
        doc["window"] = Item::ArrayOfTables(list);
    }
    doc.to_string()
}

/// A light's seed from its name (FNV-1a), the same in every run.
pub fn seed(name: &str) -> u64 {
    name.bytes().fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

/// A repeatable pseudo-random number in 0..1 for step `n` of `seed`.
fn hash01(seed: u64, n: i64) -> f32 {
    let mut h = (seed as u32).wrapping_mul(374761393).wrapping_add((n as u32).wrapping_mul(668265263));
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    (h ^ (h >> 16)) as f32 / u32::MAX as f32
}

/// Smooth value noise in 0..1.
fn noise(seed: u64, t: f32) -> f32 {
    let i = t.floor();
    let f = t - i;
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash01(seed, i as i64);
    a + (hash01(seed, i as i64 + 1) - a) * u
}

/// Brightness factor of a fire-like light at `frame`: 1 when steady, down
/// to `1 - amount` at its dimmest. A slow sway plus a quicker flutter.
pub fn flicker(seed: u64, frame: u64, amount: f32) -> f32 {
    if amount <= 0.0 {
        return 1.0;
    }
    let t = frame as f32;
    let n = noise(seed, t / 7.0) * 0.65 + noise(seed >> 32, t / 2.3) * 0.35;
    1.0 - amount.min(1.0) * n
}

/// Brightness factor of a light breathing by `amount` every `period` frames.
pub fn pulse(frame: u64, amount: f32, period: f32) -> f32 {
    if amount <= 0.0 {
        return 1.0;
    }
    let phase = (frame as f64 / period.max(1.0) as f64).fract() as f32;
    1.0 + amount * (phase * std::f32::consts::TAU).sin()
}

/// The file a map's lights live in, relative to the game folder or a mod.
pub fn file_name(map_id: u32) -> String {
    format!("Lights/Map{map_id:03}.toml")
}

/// Whether the cell `src` (x, y, w, h in pixels) of a character sheet
/// (`pixels`: straight RGBA8, `sheet_w` wide) shows something solid enough
/// to cast a shadow: a body, as opposed to an empty cell, a sparkle, or a
/// stain or glow painted in translucent pixels.
pub fn casts_shadow(pixels: &[u8], sheet_w: u32, src: [u32; 4]) -> bool {
    let [sx, sy, w, h] = src;
    let (mut seen, mut solid) = (0u32, 0u32);
    for y in sy..sy + h {
        for x in sx..(sx + w).min(sheet_w) {
            let Some(&a) = pixels.get((y as usize * sheet_w as usize + x as usize) * 4 + 3) else { continue };
            seen += (a >= 16) as u32;
            solid += (a >= 224) as u32;
        }
    }
    // Enough of the cell is drawn, and most of what is drawn is opaque.
    seen * 16 >= w * h && solid * 2 >= seen && seen > 0
}

/// What a tile on a map's bottom layer is to the light, from its id:
/// `Some(false)` for the top of a wall or a roof, `Some(true)` for a wall's
/// face (the front that comes down to the floor), `None` for anything else.
/// These are the VX Ace wall autotiles: groups A3 and A4, whose kinds come
/// in rows of eight that alternate between tops and faces.
pub fn wall_face(tile_id: i32) -> Option<bool> {
    if !(4352..8192).contains(&tile_id) {
        return None;
    }
    let kind = (tile_id - 2048) / 48;
    let row = if kind < 80 { (kind - 48) / 8 } else { (kind - 80) / 8 };
    Some(row % 2 == 1)
}

/// Covers the set cells of a `w` x `h` grid (row-major) with few
/// rectangles: runs along each row, then runs with the same columns on
/// consecutive rows joined. Returns x, y, w, h in cells.
pub fn merge_rects(w: usize, h: usize, cells: &[bool]) -> Vec<[u32; 4]> {
    let mut done: Vec<[u32; 4]> = Vec::new();
    // Rectangles still growing downwards, keyed by (x, width).
    let mut open: Vec<[u32; 4]> = Vec::new();
    for y in 0..h {
        let row = &cells[(y * w).min(cells.len())..((y + 1) * w).min(cells.len())];
        let mut runs = Vec::new();
        let mut x = 0;
        while x < row.len() {
            if row[x] {
                let start = x;
                while x < row.len() && row[x] {
                    x += 1;
                }
                runs.push((start as u32, (x - start) as u32));
            } else {
                x += 1;
            }
        }
        let mut next = Vec::with_capacity(runs.len());
        for (rx, rw) in runs {
            match open.iter().position(|r| r[0] == rx && r[2] == rw) {
                Some(i) => {
                    let mut r = open.swap_remove(i);
                    r[3] += 1;
                    next.push(r);
                }
                None => next.push([rx, y as u32, rw, 1]),
            }
        }
        done.append(&mut open);
        open = next;
    }
    done.append(&mut open);
    done.sort_by_key(|r| (r[1], r[0]));
    done
}

/// Covers the set cells with rectangles for a distance field: the field is
/// the smallest signed distance to any of them, which is only right inside
/// the cells if no point there sits on the edge of every rectangle that
/// holds it. Rectangles that merely touch (as from [`merge_rects`]) leave
/// the seam between them at distance zero, as if it were open floor, so
/// light leaks into walls along it. This cover overlaps: the row runs of
/// [`merge_rects`], the column runs, and a 2x2 patch on any corner where
/// four set cells meet that neither of those holds inside. Every point
/// strictly inside the set cells is then strictly inside some rectangle.
pub fn cover_rects(w: usize, h: usize, cells: &[bool]) -> Vec<[u32; 4]> {
    let set = |x: usize, y: usize| cells.get(y * w + x).copied().unwrap_or(false);
    let mut out = merge_rects(w, h, cells);
    let mut tr = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            tr[x * h + y] = set(x, y);
        }
    }
    for r in merge_rects(h, w, &tr) {
        let r = [r[1], r[0], r[3], r[2]];
        if !out.contains(&r) {
            out.push(r);
        }
    }
    let inside = |rs: &[[u32; 4]], x: u32, y: u32| rs.iter().any(|r| r[0] < x && x < r[0] + r[2] && r[1] < y && y < r[1] + r[3]);
    let mut patches = Vec::new();
    for y in 1..h {
        for x in 1..w {
            if set(x - 1, y - 1) && set(x, y - 1) && set(x - 1, y) && set(x, y) && !inside(&out, x as u32, y as u32) {
                patches.push([x as u32 - 1, y as u32 - 1, 2, 2]);
            }
        }
    }
    out.extend(patches);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fog_parses_clamps_and_round_trips() {
        let (f, problems) = parse("[fog]\ndensity = 0.4\ncolor = \"#102030\"\nheight = 9\n").unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        assert!(f.fog.on());
        assert_eq!(f.fog.color, [0x10, 0x20, 0x30]);
        assert_eq!(f.fog.height, 4.0);
        let back = parse(&write(&f)).unwrap().0;
        assert_eq!(back.fog, f.fog);
        assert!(!parse("").unwrap().0.fog.on());
        assert!(!write(&LightFile::default()).contains("[fog]"));
        let (_, problems) = parse("[fog]\nthickness = 1\n").unwrap();
        assert_eq!(problems.len(), 1);
    }

    #[test]
    fn ambience_defaults_follow_the_sky_and_round_trip() {
        let day = Sky { outdoor: true, intensity: 1.0, ..Default::default() };
        let night = Sky { outdoor: true, intensity: 0.3, ..Default::default() };
        let inside = Sky::default();
        let none = Ambience::default();
        let a = none.resolve(&day);
        assert!(a.wind > 0.0 && a.blend_ground && a.clouds > 0.0 && a.water && a.leaves > 0.0);
        assert_eq!(a.motes, Motes::None, "no motes unless asked for");
        let auto = Ambience { motes: Some(Motes::Auto), ..none };
        assert_eq!(auto.resolve(&day).motes, Motes::Pollen);
        let n = auto.resolve(&night);
        assert_eq!((n.motes, n.clouds), (Motes::Fireflies, 0.0), "fireflies and no cloud shadows at night");
        let i = none.resolve(&inside);
        assert_eq!((i.wind, i.blend_ground, i.clouds, i.motes, i.water, i.leaves), (0.0, false, 0.0, Motes::None, false, 0.0));
        // Written settings win, and survive a write and read.
        let text = "[sky]\noutdoor = true\n\n[ambience]\nwind = 0.2\nblend_ground = false\nmotes = \"none\"\nleaves = 0.8\n";
        let (f, problems) = parse(text).unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        let r = f.ambience.resolve(&f.sky);
        assert_eq!((r.wind, r.blend_ground, r.motes, r.leaves), (0.2, false, Motes::None, 0.8));
        let (back, _) = parse(&write(&f)).unwrap();
        assert_eq!(back.ambience, f.ambience);
        let (_, problems) = parse("[ambience]\nmotes = \"bats\"\nfog = 1\n").unwrap();
        assert_eq!(problems.len(), 2, "{problems:?}");
    }

    #[test]
    fn cover_has_no_seams_inside() {
        // The fort's step: a wide wall with a deeper part on the right, and
        // an L whose corner neither row nor column runs hold inside.
        let (w, h, cells) = grid(&[
            "#######", //
            "#######",
            "...####",
            "##.....",
            "###....",
            "###....",
        ]);
        let rects = cover_rects(w, h, &cells);
        // Nothing outside the set cells.
        for r in &rects {
            for y in r[1]..r[1] + r[3] {
                for x in r[0]..r[0] + r[2] {
                    assert!(cells[y as usize * w + x as usize], "{r:?} covers an empty cell");
                }
            }
        }
        // The field is clearly negative at every point inside the set
        // cells (sampled every quarter cell), and not inside the empty ones.
        let field = |px: f32, py: f32| {
            rects
                .iter()
                .map(|r| {
                    let (x0, y0, x1, y1) = (r[0] as f32, r[1] as f32, (r[0] + r[2]) as f32, (r[1] + r[3]) as f32);
                    let (dx, dy) = ((x0 - px).max(px - x1), (y0 - py).max(py - y1));
                    if dx < 0.0 && dy < 0.0 { dx.max(dy) } else { dx.max(0.0).hypot(dy.max(0.0)) }
                })
                .fold(f32::MAX, f32::min)
        };
        let solid = |px: f32, py: f32| {
            // Inside the union with a margin: every cell within 0.2 is set.
            [(-0.2f32, -0.2f32), (0.2, -0.2), (-0.2, 0.2), (0.2, 0.2)].iter().all(|(ox, oy)| {
                let (cx, cy) = ((px + ox).floor(), (py + oy).floor());
                cx >= 0.0 && cy >= 0.0 && (cx as usize) < w && (cy as usize) < h && cells[cy as usize * w + cx as usize]
            })
        };
        for sy in 0..=h * 4 {
            for sx in 0..=w * 4 {
                let (px, py) = (sx as f32 / 4.0, sy as f32 / 4.0);
                if solid(px, py) {
                    assert!(field(px, py) < -0.2, "seam at {px},{py}: {}", field(px, py));
                }
            }
        }
        assert_eq!(cover_rects(2, 3, &[true; 6]), vec![[0, 0, 2, 3]]);
    }

    #[test]
    fn only_solid_cells_cast_shadows() {
        // Two 8x8 cells side by side: a body, and a translucent stain.
        let mut sheet = vec![0u8; 16 * 8 * 4];
        for y in 2..8 {
            for x in 2..6 {
                sheet[(y * 16 + x) * 4 + 3] = 255;
                sheet[(y * 16 + 8 + x) * 4 + 3] = 120;
            }
        }
        assert!(casts_shadow(&sheet, 16, [0, 0, 8, 8]));
        assert!(!casts_shadow(&sheet, 16, [8, 0, 8, 8]), "a stain");
        assert!(!casts_shadow(&vec![0u8; 16 * 8 * 4], 16, [0, 0, 8, 8]), "an empty cell");
        // A few opaque pixels are a sparkle, not a body.
        let mut spark = vec![0u8; 32 * 32 * 4];
        for i in 0..9 {
            spark[(10 * 32 + 10 + i) * 4 + 3] = 255;
        }
        assert!(!casts_shadow(&spark, 32, [0, 0, 32, 32]));
        // A cell outside the sheet is empty.
        assert!(!casts_shadow(&sheet, 16, [16, 0, 8, 8]));
    }

    #[test]
    fn wall_tiles_are_tops_or_faces() {
        // A3: roofs, then walls. A4: wall tops, then wall faces.
        assert_eq!(wall_face(4352), Some(false));
        assert_eq!(wall_face(4352 + 8 * 48), Some(true));
        assert_eq!(wall_face(4352 + 16 * 48 + 47), Some(false));
        assert_eq!(wall_face(5888), Some(false));
        assert_eq!(wall_face(5888 + 8 * 48), Some(true));
        assert_eq!(wall_face(8191), Some(true));
        // Ground autotiles and plain tiles are neither.
        assert_eq!(wall_face(4351), None);
        assert_eq!(wall_face(8192), None);
        assert_eq!(wall_face(0), None);
    }

    const SAMPLE: &str = r##"
ambient = "#203040"
darkness = 0.8
glow = 0.5
shadows = true
occluders = "impassable"
shadow_length = 0.7

[[light]]
id = "torch"
x = 3.5
y = 4
radius = 5
color = [255, 176, 96]
flicker = 0.3
cone = { direction = 270, spread = 45 }
offset = [0, -8]
switch = 7

[[light]]
follow = "player"
radius = 2
shadows = false

[[light]]
follow = 12
color = "ff0000"

[[graphic]]
name = "!Flame"
index = 6
radius = 4
flicker = 0.35
"##;

    #[test]
    fn parses_every_setting() {
        let (f, errors) = parse(SAMPLE).unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(f.ambient, [0x20, 0x30, 0x40]);
        assert_eq!((f.darkness, f.glow, f.shadows, f.shadow_length), (0.8, 0.5, true, 0.7));
        assert_eq!(f.occluders, Occluders::Impassable);
        assert_eq!(f.lights.len(), 3);
        let t = &f.lights[0];
        assert_eq!((t.id.as_str(), t.x, t.y, t.radius), ("torch", 3.5, 4.0, 5.0));
        assert_eq!(t.color, [255, 176, 96]);
        assert_eq!(t.flicker, 0.3);
        assert_eq!(t.cone, Some(Cone { direction: 270.0, spread: 45.0, softness: 15.0 }));
        assert_eq!(t.offset, [0.0, -8.0]);
        assert_eq!(t.switch, Some(7));
        assert_eq!(t.shadows, None);
        assert_eq!(f.lights[1].follow, Follow::Player);
        assert_eq!(f.lights[1].id, "light2");
        assert_eq!(f.lights[1].shadows, Some(false));
        assert_eq!(f.lights[2].follow, Follow::Event(12));
        assert_eq!(f.lights[2].color, [255, 0, 0]);
        assert_eq!(f.lights[2].radius, 3.0, "default radius");
        assert_eq!(f.graphics.len(), 1);
        let g = &f.graphics[0];
        assert_eq!((g.name.as_str(), g.index, g.light.radius, g.light.flicker), ("!Flame", Some(6), 4.0, 0.35));
    }

    #[test]
    fn bad_entries_are_reported_and_skipped() {
        let text = "darkness = \"very\"\ncolour = 1\n[[light]]\nx = 1\n[[light]]\nx = 1\ny = 2\ncolor = \"#12\"\nfollow = \"cat\"\n";
        let (f, errors) = parse(text).unwrap();
        assert_eq!(f.darkness, 0.0);
        assert_eq!(f.lights.len(), 1, "the light without y is skipped");
        assert_eq!(f.lights[0].color, [255, 255, 255]);
        let all = errors.join("\n");
        for needle in ["darkness", "colour", "needs x and y", "color", "follow"] {
            assert!(all.contains(needle), "{needle} missing from {all}");
        }
        assert!(parse("[[light]\nx=").is_err());
        assert_eq!(parse("").unwrap().0, LightFile::default());
    }

    #[test]
    fn writes_what_it_reads() {
        let (f, _) = parse(SAMPLE).unwrap();
        let text = write(&f);
        let (again, errors) = parse(&text).unwrap();
        assert!(errors.is_empty(), "{errors:?}\n{text}");
        assert_eq!(again, f, "{text}");
        assert_eq!(write(&LightFile::default()), "");
        assert_eq!(file_name(7), "Lights/Map007.toml");
        assert_eq!(file_name(1234), "Lights/Map1234.toml");
    }

    const SAMPLE_NEW: &str = r##"
bounce = 0.25
bloom = 3
relief = 0.6
contact = 0.1
exposure = 1.5
saturation = 0.8
contrast = 9
character_shadows = false

[sky]
color = "#c0d8ff"
intensity = 0.6
direction = 80
outdoor = true
shadows = false

[[light]]
x = 2
y = 3
height = 0.5
sprite = { name = "!Flame", index = 3, direction = 8, animate = false }

[[light]]
x = 5
y = 3.5
radius = 6
cone = { direction = 100, spread = 0, softness = 0 }
shaft = { width = 2, glass = 1.5, rise = 0.5, spread = 0.25 }

[[graphic]]
name = "!Candle"
height = 0.75
sprite = { name = "!Candle" }

[[window]]
x = 7
y = 2

[[window]]
id = "east"
x = 10.5
y = 3
width = 2
height = 1.5
style = "round"
drop = 1
length = 7
direction = 120
color = "#ffeedd"
intensity = 0.5
shadows = true
switch = 4
"##;

    #[test]
    fn parses_new_settings() {
        let (f, errors) = parse(SAMPLE_NEW).unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!((f.bounce, f.bloom, f.relief, f.contact), (0.25, 1.0, 0.6, 0.1), "bloom clamped to 1");
        assert_eq!((f.exposure, f.saturation, f.contrast), (1.5, 0.8, 4.0), "contrast clamped to 4");
        assert!(!f.character_shadows);
        assert_eq!(
            f.sky,
            Sky { color: [0xc0, 0xd8, 0xff], intensity: 0.6, direction: 80.0, outdoor: true, shadows: false }
        );
        let l = &f.lights[0];
        assert_eq!(l.height, 0.5);
        assert_eq!(
            l.sprite,
            Some(Fixture { name: "!Flame".into(), index: 3, direction: 8, animate: false })
        );
        assert_eq!(l.shaft, None);
        assert_eq!(f.lights[1].shaft, Some(Shaft { width: 2.0, glass: 1.5, rise: 0.5, spread: 0.25 }));
        let g = &f.graphics[0].light;
        assert_eq!(g.height, 0.75);
        assert_eq!(g.sprite, Some(Fixture { name: "!Candle".into(), index: 0, direction: 2, animate: true }));
        assert_eq!(f.windows.len(), 2);
        assert_eq!(f.windows[0], WindowDef { id: "window1".into(), x: 7.0, y: 2.0, ..Default::default() });
        let w = &f.windows[1];
        assert_eq!(
            *w,
            WindowDef {
                id: "east".into(),
                x: 10.5,
                y: 3.0,
                width: 2.0,
                height: 1.5,
                style: WindowStyle::Round,
                drop: 1.0,
                length: 7.0,
                direction: Some(120.0),
                color: Some([0xff, 0xee, 0xdd]),
                intensity: 0.5,
                shadows: Some(true),
                switch: Some(4),
            }
        );
    }

    #[test]
    fn writes_what_it_reads_with_new_settings() {
        let (f, _) = parse(SAMPLE_NEW).unwrap();
        let text = write(&f);
        let (again, errors) = parse(&text).unwrap();
        assert!(errors.is_empty(), "{errors:?}\n{text}");
        assert_eq!(again, f, "{text}");
        // Defaults stay out of the file.
        assert!(!text.contains("animate = true") && !text.contains("index = 0"), "{text}");
        let only_sky = LightFile { sky: Sky { outdoor: true, ..Sky::default() }, ..Default::default() };
        assert_eq!(write(&only_sky), "[sky]\noutdoor = true\n");
        let window = LightFile { windows: vec![WindowDef { id: "window1".into(), ..Default::default() }], ..Default::default() };
        assert_eq!(write(&window), "[[window]]\nx = 0\ny = 0\n");
    }

    #[test]
    fn overlays_setting_reads_and_writes() {
        assert!(!parse("").unwrap().0.keep_overlays);
        let (f, errors) = parse("overlays = \"replace\"").unwrap();
        assert!(errors.is_empty() && !f.keep_overlays);
        assert_eq!(write(&f), "", "the default stays out of the file");
        let (f, errors) = parse("overlays = \"keep\"").unwrap();
        assert!(errors.is_empty() && f.keep_overlays);
        assert_eq!(write(&f), "overlays = \"keep\"\n");
        let (f, errors) = parse("overlays = true").unwrap();
        assert!(!f.keep_overlays);
        assert_eq!(errors, vec!["overlays: expected \"replace\" or \"keep\"".to_string()]);
    }

    #[test]
    fn bad_new_entries_are_reported_and_skipped() {
        let text = r##"
bloom = "lots"
character_shadows = "yes"
[sky]
colour = "#ffffff"
outdoor = "maybe"
[[light]]
x = 1
y = 1
sprite = { index = 2 }
[[light]]
x = 1
y = 1
sprite = { name = "!Flame", index = 9, direction = 5, speed = 2 }
shaft = { width = "wide", depth = 1 }
[[graphic]]
name = "!Flame"
shaft = { width = 1 }
[[window]]
x = 1
[[window]]
x = 1
y = 1
style = "gothic"
pane = 3
switch = -1
"##;
        let (f, errors) = parse(text).unwrap();
        let all = errors.join("\n");
        for needle in [
            "bloom: expected a number",
            "character_shadows: expected true or false",
            "sky: unknown setting \"colour\"",
            "sky: outdoor",
            "light 1: sprite: needs a name",
            "light 2: sprite.index",
            "light 2: sprite.direction",
            "light 2: sprite.unknown setting \"speed\"",
            "light 2: shaft.width",
            "light 2: shaft.unknown setting \"depth\"",
            "graphic 1: unknown setting \"shaft\"",
            "window 1: needs x and y",
            "window 2: style",
            "window 2: unknown setting \"pane\"",
            "window 2: switch",
        ] {
            assert!(all.contains(needle), "{needle} missing from {all}");
        }
        assert_eq!(f.bloom, LightFile::default().bloom);
        assert!(f.character_shadows);
        assert_eq!(f.sky, Sky::default());
        assert_eq!(f.lights[0].sprite, None);
        assert_eq!(f.lights[1].sprite, Some(Fixture { name: "!Flame".into(), index: 0, direction: 2, animate: true }));
        assert_eq!(f.lights[1].shaft, Some(Shaft { width: 1.0, glass: 1.0, rise: 0.0, spread: 0.12 }));
        assert_eq!(f.graphics[0].light.shaft, None);
        assert_eq!(f.windows.len(), 1, "the window without y is skipped");
        assert_eq!((f.windows[0].id.as_str(), f.windows[0].style, f.windows[0].switch), ("window2", WindowStyle::Arched, None));
    }

    #[test]
    fn window_light_numbers() {
        let w = WindowDef {
            id: "east".into(),
            x: 4.0,
            y: 2.0,
            width: 2.0,
            height: 1.5,
            drop: 1.0,
            length: 6.0,
            intensity: 0.5,
            switch: Some(3),
            ..Default::default()
        };
        let sky = Sky { color: [10, 20, 30], intensity: 0.8, direction: 100.0, ..Sky::default() };
        let l = w.light(&sky);
        assert_eq!(l.id, "window:east");
        // Centred on the window: tiles 4 and 5 have their centres at 4 and 5.
        assert_eq!((l.x, l.y), (4.5, 3.5), "sill at the bottom of the wall below row 2");
        assert_eq!((l.radius, l.color, l.intensity, l.falloff), (6.0, [10, 20, 30], 0.4, 0.6));
        assert_eq!(l.cone, Some(Cone { direction: 100.0, spread: 0.0, softness: 0.0 }));
        assert_eq!(l.shaft, Some(Shaft { width: 1.5, glass: 1.5, rise: 1.0, spread: 0.12 }));
        assert_eq!((l.size, l.height, l.shadows, l.switch), (0.5, 3.0, None, Some(3)));
        assert_eq!((l.follow, l.sprite.clone()), (Follow::None, None));
        let own = WindowDef { direction: Some(70.0), color: Some([1, 2, 3]), shadows: Some(true), ..w }.light(&sky);
        assert_eq!((own.cone.unwrap().direction, own.color, own.shadows), (70.0, [1, 2, 3], Some(true)));
    }

    fn grid(rows: &[&str]) -> (usize, usize, Vec<bool>) {
        let cells = rows.iter().flat_map(|r| r.chars().map(|c| c == '#')).collect();
        (rows[0].len(), rows.len(), cells)
    }

    #[test]
    fn merges_cells_into_rectangles() {
        let (w, h, cells) = grid(&[
            "##..###", //
            "##..###",
            "......#",
            "####..#",
        ]);
        let rects = merge_rects(w, h, &cells);
        assert_eq!(rects, vec![[0, 0, 2, 2], [4, 0, 3, 2], [6, 2, 1, 2], [0, 3, 4, 1]]);
        // Every set cell is covered exactly once, and nothing else.
        let mut covered = vec![0; w * h];
        for r in &rects {
            for y in r[1]..r[1] + r[3] {
                for x in r[0]..r[0] + r[2] {
                    covered[y as usize * w + x as usize] += 1;
                }
            }
        }
        for (i, c) in cells.iter().enumerate() {
            assert_eq!(covered[i], *c as i32, "cell {i}");
        }
        assert!(merge_rects(3, 2, &[false; 6]).is_empty());
        assert_eq!(merge_rects(2, 3, &[true; 6]), vec![[0, 0, 2, 3]]);
    }

    #[test]
    fn flicker_is_repeatable_varied_and_bounded() {
        let a = seed("file:torch");
        assert_eq!(a, seed("file:torch"));
        assert_ne!(a, seed("file:torch2"));
        let run: Vec<f32> = (0..600).map(|f| flicker(a, f, 0.4)).collect();
        assert_eq!(run, (0..600).map(|f| flicker(a, f, 0.4)).collect::<Vec<_>>(), "same frames, same light");
        assert!(run.iter().all(|&k| (0.6..=1.0).contains(&k)), "within 1 - amount .. 1");
        let (lo, hi) = run.iter().fold((1.0f32, 0.0f32), |(lo, hi), &k| (lo.min(k), hi.max(k)));
        assert!(hi - lo > 0.15, "it actually flickers: {lo}..{hi}");
        assert!(run.windows(2).all(|w| (w[0] - w[1]).abs() < 0.1), "no jumps between frames");
        let other: Vec<f32> = (0..600).map(|f| flicker(seed("file:torch2"), f, 0.4)).collect();
        assert_ne!(run, other, "two torches do not flicker in step");
        assert_eq!(flicker(a, 17, 0.0), 1.0);
        assert!((pulse(0, 0.5, 120.0) - 1.0).abs() < 1e-6);
        assert!((pulse(30, 0.5, 120.0) - 1.5).abs() < 1e-4);
        assert!((pulse(90, 0.5, 120.0) - 0.5).abs() < 1e-4);
        assert_eq!(pulse(30, 0.5, 120.0), pulse(150, 0.5, 120.0));
    }
}
