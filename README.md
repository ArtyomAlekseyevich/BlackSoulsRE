# Black Souls RE

A new engine and map editor for **Black Souls** (and other RPG Maker VX Ace games), written in Rust. It runs your own copy of the game unmodified, with real lighting, widescreen, smooth motion and sharp text.

![Title screen](docs/screenshots/title.jpg)

| | |
|---|---|
| ![Sunlight through tower windows](docs/screenshots/tower.jpg) | ![Lamplit cemetery stairs](docs/screenshots/cemetery.jpg) |
| ![Witch's house at dusk](docs/screenshots/witch-house.jpg) | ![Ice palace by moonlight](docs/screenshots/ice-palace.jpg) |

- **Lighting:** every light comes from a source (torches, lamps, windows, the sky), with soft shadows, bloom and fog. About 150 maps are lit.
- **Display:** widescreen, borderless fullscreen, sharp high-resolution text, and motion smoothing on high-refresh screens.
- **Battle screen:** a new party HUD with portraits and animated bars, damage numbers, and enemy targeting on the field.
- **Controls:** WASD, mouse (click to walk) and gamepads.
- **Mods:** loose files in `mods/` load on top of the game.
- **Editor:** maps, events, tilesets, lighting and map music, with a live in-game preview.

> No game files are included. You need your own copy of Black Souls.

## Download

Get the latest build for Windows or Linux from [Releases](https://github.com/ArtyomAlekseyevich/BlackSoulsRE/releases/latest). There's nothing to install.

1. Unpack it anywhere.
2. Run `rgx-launcher` and choose **Play** or **Editor**.
3. The first time, pick your Black Souls folder (the one with `Game.exe`).

`rgx-player` and `rgx-editor` can also be started directly.

The launcher tells you when there's a new version and can install it for you (**Update now**). If something goes wrong, **Report a problem** at the bottom of the launcher packs the logs into a zip and opens a new issue to drag it into.

If your copy of the game has no `Audio` and `Graphics/Titles1` folders, it also needs the [RPG Maker VX Ace RTP](https://www.rpgmakerweb.com/run-time-package) (otherwise it closes right at the title screen). The launcher tells you when it does. The RTP is found where its Windows installer puts it, or in Wine's default prefix on Linux. You can also copy its folder in beside the player as `rtp/`, or pick it from the launcher (saved as `rtp_dir` in `rgx.toml`).

Saves and settings stay next to the player. Your game folder is never changed.

## Controls

| Key | Action |
|---|---|
| WASD / arrows | Move |
| Z / Enter / Space | Confirm |
| X / Esc | Cancel / menu |
| Shift | Dash |
| Mouse | Click to walk or choose; right-click for the menu |
| F1 | List all keys |
| F11 / Alt+Enter | Fullscreen |
| F10 | Scaling mode |
| F12 | Restart |

Every setting, key bindings included, is in `rgx.toml`.

## Editor

![Editor](docs/screenshots/editor.png)

Choose **Editor** in the launcher, or run `rgx-editor`. It paints with the game's own renderer, so lighting shows exactly as in game. Edits are saved as a mod, never into the game. Press F1 for its shortcuts.

## Mods

Each folder in `mods/` is layered over the game in name order, using the game's folder layout (`Graphics/`, `Audio/`, `Data/`). Switch mods on and off in the launcher's **Mods** panel (it writes `disabled_mods` in `rgx.toml`). Two extras:

- `Lights/MapNNN.toml`: a map's lighting ([format](crates/core/src/lights.rs))
- `Data/MapNNN.layers`: extra tile layers ([format](crates/formats/src/layers.rs))

Included: `mods/lighting` (the map lighting), `mods/rebrand` (the title screen) and `mods/battle_ui` (the battle screen; switch it off for the game's own).

## Building

Requires Rust, Ruby 3.4 with headers, and a GPU with Vulkan, Metal, DirectX 12 or OpenGL 3.3.

```sh
cargo build --release
cargo test --workspace
```

`scripts/package.sh <version>` builds a release package. Pushing a `v*` tag builds and publishes one for both systems.

| Crate | Contents |
|---|---|
| `formats` | Marshal, `.rgss3a` archives, layer files |
| `core` | Mod file system, lighting files, shared settings |
| `bitmap`, `tilemap` | Bitmaps, text and tilemap geometry |
| `gfx` | wgpu renderer and lighting shaders |
| `audio` | Sound |
| `runtime` | RGSS3 runtime with embedded Ruby (`src/prelude/*.rb`) |
| `player`, `editor` | The two apps |
| `launcher` | `rgx-launcher`: starts either one |
| `tools` | `rgx-extract` and art scripts |

## Contributors

- [ArtyomAlekseyevich](https://github.com/ArtyomAlekseyevich): creator and maintainer
- Claude (Anthropic's AI model): co-developer

## License

[MIT](LICENSE), including the art in `mods/`. Black Souls belongs to its creators; this project is unofficial and not affiliated with them or the makers of RPG Maker.
