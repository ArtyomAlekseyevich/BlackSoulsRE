# Black Souls RE

A modern engine, player and map editor for **Black Souls** and other RPG Maker VX Ace games.

**rgx** is an original reimplementation of the RGSS3 runtime in Rust, with Ruby embedded. It runs your own copy of a VX Ace game unmodified and adds the things the original engine never had:

- **Sharper visuals:** high-resolution text and window contents.
- **Smoother play:** motion smoothing (interpolation) between the game's frames on high-refresh displays.
- **Display options:** proper borderless fullscreen, scaling modes and widescreen.
- **Dynamic lighting:** soft shadows from walls and characters, light through windows, bounce light, bloom and volumetric fog, all set up per map in plain text files.
- **Living outdoor maps:** swaying foliage, soft borders between ground types, cloud shadows, falling leaves and glints on water.
- **Modern controls:** WASD movement, full mouse support in menus and on the map (click to walk), and gamepad support.
- **Mods:** loose files layered over the game, with no repacking.
- **An editor (`rgx-editor`):** maps, events, tilesets, extra tile layers and a lighting tool with a live preview.

> **No game files are included.** You need your own legally obtained copy of the game. Nothing from it is in this repository, and the engine does not modify it.

## Download

Ready-to-run builds for **Windows** and **Linux** are on the [Releases page](https://github.com/ArtyomAlekseyevich/BlackSoulsRE/releases/latest). There is nothing else to install.

1. Unpack the download anywhere.
2. Start `rgx-player` (`rgx-player.exe` on Windows).
3. The first time, pick your Black Souls folder (the one with `Game.exe`). The choice is remembered in `rgx.toml`.

Settings, mods and saves are kept beside the player. The game's own folder and saves are never changed.

## Building

Requirements:

- Rust (stable, 2021 edition)
- Ruby 3.4 with its development headers. The runtime embeds Ruby through [magnus](https://github.com/matsadler/magnus).
- A GPU with Vulkan, Metal or DirectX 12 (through [wgpu](https://wgpu.rs))

```sh
cargo build --release
```

`scripts/package.sh <version>` builds the same self-contained package as the releases, with the Ruby library bundled. Pushing a `v*` tag runs it on GitHub for both systems and publishes a release.

`cargo build` gives these binaries:

| Binary         | What it is                                                     |
|----------------|----------------------------------------------------------------|
| `rgx-player`   | Plays the game in a window or fullscreen                       |
| `rgx-editor`   | The map, event and lighting editor                             |
| `rgx-run`      | Runs the game headless, for scripted tests and screenshots     |
| `rgx-extract`  | Unpacks a game's `.rgss3a` archive, for looking at its data    |

## Playing

Copy or link your game folder (the one with `Game.exe` and `Game.rgss3a`) to `game/`, or pass its path:

```sh
rgx-player path/to/game
```

Settings are kept in `rgx.toml` (in the working folder when it has one, otherwise beside the player), which is created with comments the first time you run the player. Press F1 in game to see the current key bindings.

| Key              | Action                                                        |
|------------------|---------------------------------------------------------------|
| WASD / arrows    | Move (set `wasd = false` for the classic layout)              |
| Z / Enter / Space| Confirm                                                       |
| X / Esc          | Cancel / menu                                                 |
| Shift            | Dash                                                          |
| Mouse            | Point and click in menus, click to walk, right-click for the menu |
| F2               | Frame rates in the title bar                                  |
| F3               | Testing kit: teleport between maps, walk through walls, toggles |
| F4               | Motion smoothing on/off                                       |
| F10              | Scaling mode                                                  |
| F11 / Alt+Enter  | Fullscreen                                                    |
| F12              | Restart                                                       |

## Mods

Each folder in `mods/` is mounted over the game in name order, so a mod's files replace or add to the game's. A mod uses the game's own folder layout (`Graphics/`, `Audio/`, `Data/`), plus a few folders of its own:

- **`Lights/MapNNN.toml`:** lighting for map NNN. It sets the ambient light, the sky, lights, windows, fog and ambience. The format is documented at the top of [`crates/core/src/lights.rs`](crates/core/src/lights.rs).
- **`Data/MapNNN.layers`:** extra tile layers that can use any tileset. See [`crates/formats/src/layers.rs`](crates/formats/src/layers.rs).

Included mods:

- **`mods/lighting`:** hand-made lighting for the game's maps, and a wall-torch sprite.
- **`mods/rebrand`:** the Black Souls RE title screen.

## Editor

```sh
rgx-editor path/to/game
```

The editor is a dockable workspace with these panels:

- **Outliner:** every map, with search and sorting by name, id or the order you meet maps in the game.
- **Viewport:** the map, painted with the same renderer the game uses, lighting included.
- **Tileset palette.**
- **Event editor.**
- **Lighting tool:** select several lights at once and edit them together.

Edits are saved into a mod (`mods/editor` by default), never into the game. Play (F5) starts the game from the editor.

## Project layout

| Crate              | Contents                                                    |
|--------------------|-------------------------------------------------------------|
| `crates/formats`   | Ruby Marshal, `.rgss3a` archives, extra layer files         |
| `crates/core`      | File system with mods, lighting files, shared settings      |
| `crates/bitmap`    | Bitmaps and text drawing                                    |
| `crates/tilemap`   | VX Ace tilemap and autotile geometry                        |
| `crates/gfx`       | The wgpu renderer, lighting and effects shaders             |
| `crates/audio`     | Audio playback                                              |
| `crates/runtime`   | The RGSS3 runtime: embedded Ruby, the script-facing API (`src/prelude/*.rb`) |
| `crates/player`    | The game window, input and settings                         |
| `crates/editor`    | The editor                                                  |
| `crates/tools`     | `rgx-extract` and art scripts                               |

Run the tests with `cargo test --workspace`.

## Contributors

- [ArtyomAlekseyevich](https://github.com/ArtyomAlekseyevich): creator and maintainer
- Claude (Anthropic's AI model): co-developer of the engine, editor and tooling

## License

The code in this repository is released under the [MIT License](LICENSE). The art in `mods/` was made for this project and is under the same license.

Black Souls and its assets belong to their creators. This project is unofficial and not affiliated with them or with the makers of RPG Maker.
