## What's new

- **Fix:** the game no longer closes without a word on graphics cards that lack compute support, such as older cards and drivers or OpenGL-only setups ([#2](https://github.com/ArtyomAlekseyevich/BlackSoulsRE/issues/2)). Their lighting preview in the editor works now too.
- **Errors are shown:** when the game or the renderer stops with an error, a message says what happened instead of the window just closing.
- **Logs:** every run writes `rgx-player.log` with your graphics card, settings and everything the game printed, kept beside the player.
- **Report a problem:** a new link at the bottom of the launcher packs the logs and settings into one zip and opens a new issue page to drag it into.
- **Updates:** the launcher tells you when a new version is out and can install it with one click (**Update now**). Your settings and saves are kept. Turn the check off with `check_updates = false` in `rgx.toml`.

This is the last version you need to download by hand.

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
