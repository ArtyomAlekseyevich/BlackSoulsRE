//! Drawing: the display list the game logic produces each tick, and the GPU
//! renderer that turns it into pixels at any output resolution.

mod lighting;
pub mod render;
pub mod scene;
pub mod window;

pub use render::Renderer;
pub use scene::{Blend, Cmd, Frame, Light, Lighting, Mix, Quad, Table, TexId, TilemapCmd, Upload};
