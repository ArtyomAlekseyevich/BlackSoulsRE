## What's new

- **Fix:** older graphics cards that run the game through OpenGL, such as Intel HD Graphics from around 2012, drew squashed pictures and wrong lighting. The same bug could use far too much graphics memory, which is the likely cause of the game closing at startup on them ([#2](https://github.com/ArtyomAlekseyevich/BlackSoulsRE/issues/2)).
- **Fix:** the title screen is no longer black after choosing "To Title" in the game.
- **Driver crashes are logged:** on Windows, when a graphics driver crashes, `rgx-crash.log` now says so and names the file at fault. If the game still closes on you, use **Report a problem** in the launcher.
- **Editor:** pick a map's music and listen to it, and a more compact look.

If you have v0.2.2, the launcher offers this update by itself.

## Download

| System | File |
|---|---|
| Windows 10/11 (64-bit) | `BlackSoulsRE-…-windows-x86_64.zip` |
| Linux (64-bit) | `BlackSoulsRE-…-linux-x86_64.tar.gz` |

Nothing else to install.

## How to play

1. Unpack the download anywhere.
2. Start **rgx-launcher** (`rgx-launcher.exe` on Windows) and choose **Play** (or **Editor**).
3. The first time, pick your Black Souls folder (the one with `Game.exe`). The choice is remembered.

`rgx-player` and `rgx-editor` can still be started directly.

You need your own copy of the game; no game files are included. Saves go in the `saves` folder beside the player, and the game's own saves are left alone.

Keys, settings and the editor are explained in `README.txt` inside the download. If something goes wrong, `rgx-crash.log` beside the player says what happened: please attach it to an issue.

Windows may warn that the app is from an unknown publisher, because the build is not code-signed. Choose **More info → Run anyway**.
