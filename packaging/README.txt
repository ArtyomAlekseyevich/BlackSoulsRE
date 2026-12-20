Black Souls RE
==============

A new engine for Black Souls: sharper rendering, real lighting, widescreen,
smooth motion, mouse and gamepad support. You need your own copy of the
game; nothing from it is included here.


Playing
-------

1. Unpack this folder anywhere.
2. Start rgx-launcher (rgx-launcher.exe on Windows) and choose Play, or
   Editor for the map editor. Enter starts the highlighted one, P plays,
   E edits.
3. The first time, pick your Black Souls folder: the one that holds
   Game.exe ("Choose folder..." at the bottom of the launcher, or the game
   asks when it starts). It is remembered in rgx.toml.

rgx-player and rgx-editor can also be started directly. Instead of picking
a folder, you can put the game in a folder named "game" next to them, or
copy everything here into the game's own folder.

If your copy of the game has no Audio and Graphics/Titles1 folders, it
also needs the RPG Maker VX Ace RTP (the launcher says so), or it closes
right at the title screen. Get it from
https://www.rpgmakerweb.com/run-time-package and install it, or put its
folder here as "rtp", or pick it with "Choose its folder..." in the
launcher.

Your saves go in the "saves" folder here; the game's original saves are
left alone.


Keys
----

Arrow keys or WASD  move            Shift        dash
Z, Enter, Space     confirm         X, Esc       cancel / menu
F1                  list all keys   F11          fullscreen
F10                 scaling mode    F12          restart

The mouse works too: click to walk, talk and pick menu items, right click
for the menu. Gamepads work as soon as they are plugged in.

All settings, including key bindings, are in rgx.toml (created on first
start, with an explanation beside every setting).


Mods and the editor
-------------------

The "mods" folder holds the lighting, title-screen and battle-screen mods.
Any folder you add there is loaded on top of the game, in name order.
Switch mods on and off with "Mods" at the bottom of the launcher (or press
M there); switch off "battle_ui" to get the game's own battle screen back.

rgx-editor is the map and lighting editor (Editor in the launcher). It
finds the game the same way the player does. Press F1 in it for its
keyboard shortcuts.


Linux notes
-----------

Needs a Vulkan driver (Mesa or the NVIDIA driver; most systems have one).
If double-clicking does nothing, run ./rgx-player from a terminal to see
why.


Problems
--------

If the game stops with an error, it says so in a box, and rgx-crash.log
next to the player has the details. Every run also writes rgx-player.log
(the run before is kept as rgx-player.old.log), with your graphics card,
settings and everything the game printed.

To report a bug, click "Report a problem" at the bottom of the launcher.
It saves the logs and settings into one rgx-report-....zip here and opens
a new issue page: describe what happened and drag the zip in. Or open an
issue yourself: https://github.com/ArtyomAlekseyevich/BlackSoulsRE/issues

If the game will not start on your graphics card, updating its driver may
help. To try another graphics API, set the environment variable
WGPU_BACKEND to dx12, vulkan or gl before starting it.


Updates
-------

The launcher checks for a new version when it starts and offers to
install it ("Update now", or U). Your settings, saves and the editor's
mod are kept; the bundled mods (lighting, rebrand, battle_ui) are
replaced, so keep your own changes in a mod of your own.
"rgx-launcher --update" does the same from a terminal. To stop checking,
set check_updates = false in rgx.toml.

MIT licensed. Not affiliated with the makers of Black Souls or RPG Maker.
