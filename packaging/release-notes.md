## What's new

- **Fix:** copies of the game without RPG Maker's stock files (title screens, sounds) no longer close as soon as they start ([#1](https://github.com/ArtyomAlekseyevich/BlackSoulsRE/issues/1)). The engine now uses the **RPG Maker VX Ace RTP** for them: from its install folder, an `rtp` folder beside the player, or a folder you pick in the launcher. The launcher tells you when your copy needs it and links to the [download](https://www.rpgmakerweb.com/run-time-package).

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
