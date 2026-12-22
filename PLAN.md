# SLAB

An original wallpaper player for Windows, in Rust, that plays the Wallpaper Engine (WE) library already on this PC. It has its own name, interface, icons and code. No WE code or files are copied: SLAB reads the installed WE folder in place, so WE has to stay installed in Steam. It does not have to run.

Status: **built, version 1.1.0** (December 2026).

## What it does

- Plays scenes, videos, web pages and presets, on every screen: separate, stretched or cloned.
- Library with search, tags, folders, sorting and favorites; settings for each wallpaper.
- Workshop: browse, subscribe, unsubscribe.
- Playlists with timer, order and 27 transitions.
- Rules for pausing, muting or stopping: focused, maximized or full screen window, sound, battery, screen asleep, single programs.
- Reacts to sound and mouse, shows the playing song.
- Editor for scenes, with all 57 effects. Publishing is left to WE ("Edit in Wallpaper Engine" button).
- Quick switcher (`Ctrl+Alt+S`): a small window with search, sorting and the cards. Its own process (`--switch`), gone when closed.
- Themes (Settings, Look): five dark and five light ones, an accent color of your own, and a maker for new ones (background, text, accent; the rest follows from these). Dark, light or like Windows picks between the chosen dark and light theme.
- Icons scatter into pixels and gather into the next one when a state changes, and scatter once when a plain icon button is clicked (`morph` in `kit.rs`, from the user's own website). Nothing moves on its own, and `Movement in this window` switches it off.
- Tray icon, hotkeys, screensaver, own picture as Windows background, icon hiding.
- On first start it takes over the wallpaper, options and playlists set in WE. It never writes to WE's settings.

Not there: application (.exe) wallpapers, RGB lighting, phone app, shadows, choosing the recording device.

## How it is built

| Folder | What |
|---|---|
| `crates/formats` | Reads `project.json`, packages, textures, models, Steam's files. Every size and offset is checked |
| `crates/engine` | Direct3D 11 renderer: scenes, particles, scripts, text, sound, video, web |
| `crates/slab` | The program `slab.exe`: player, interface (egui), tray, rules, installer, screensaver |
| `crates/steam` | `slab-steam.exe`, the helper that talks to Steam. Runs only while it is needed |

`slab.exe` is one program with several modes:

| Start | Mode |
|---|---|
| no argument | Interface. Starts the player if it is not running. Closing it frees all its memory |
| `--player` | The wallpaper itself |
| `--switch` | Quick switcher |
| `/s`, `/p <window>`, `/c` | Screensaver, its preview, its settings |
| `-control <command>` | `status`, `getWallpaper`, `openWallpaper -file`, `openPlaylist -playlist`, `screenshot`, `quit` and more |
| `--install`, `--uninstall` | Copies itself to the user folder and back out, without a word |
| `--update` | Installs, then opens the interface. Says so when it did not work |
| `--pack <file>` | Makes the setup file out of itself and the parts next to it |
| no argument, as `SlabSetup.exe` | Asks, then does the same as `--update` |

Interface and player are separate processes that talk through window messages, so a crash in one leaves the other alone.

Workshop files come from strangers: paths cannot leave the wallpaper's folder, scripts get no files or network and have limits on time and memory, web wallpapers stay in WebView2's sandbox.

The helper tells Steam it is app 431960 (Wallpaper Engine), so Steam can show WE as running while the Workshop page is open. The README says so.

## Build and install

`make-setup.cmd` builds everything into one file, `SlabSetup.exe`: it is `slab.exe` with `slab-steam.exe` and `steam_api64.dll` behind it. The C runtime is linked in, so a fresh Windows needs nothing else.

It goes to `%LOCALAPPDATA%\Programs\Slab`, with a Start menu entry and an entry in Windows' list of apps. No admin rights. Settings are in `%APPDATA%\Slab`, the shader cache and `log.txt` in `%LOCALAPPDATA%\Slab`. Uninstalling keeps the settings. Starting with Windows is off until switched on, and only an installed copy can register itself.

`SLAB_HOME` moves all settings, cache and log elsewhere. Always set it for tests.

## Updates

When the interface opens, it asks GitHub for the latest release of `floopcsbusiness/slab` on its own thread (`ui/update.rs`). Errors and no connection say nothing. The player alone and the quick switcher never ask. A newer version shows a line with a button. The button downloads `SlabSetup.exe`, compares it with the SHA-256 that GitHub gives for it, and starts it with `--update`. The switch is in Settings, Help.

To release: raise `version` in `Cargo.toml`, commit, run `make-setup.cmd`, push, and make a release with the tag `v<version>` and `SlabSetup.exe` in it. The names have to be exactly these.

## How close to WE

361 scenes were compared with pictures of WE itself (difference 0 to 255): about 268 within 2, 300 within 4, 324 within 8. 14 have no reference picture, one is a broken upload. A few follow the time of day or chance. All 48 videos and all 9 web wallpapers play.

The visible differences are glow that is too bright, lights and audio bars in single scenes.

Known gaps: camera shake and light strength are estimates. The particle rule `maintaindistancebetweencontrolpoints` does nothing, which only shows when its end points move.

## Measured

1920x1080, 30 fps, percent of one processor core and private memory:

| | SLAB | WE |
|---|---|---|
| A scene | 1.8%, 21 MB | 1.9%, 38 MB |
| Another scene | 1.0%, 20 MB | 1.3%, 24 MB |
| A video | 2.0 to 2.3%, 58 to 74 MB | 3.5%, 80 MB |
| Interface open, idle | 0.03%, about 3% while the chosen wallpaper has an animated preview, 27 to 32 MB | 17 to 21%, 262 MB |

## Not tested

Several real monitors, lock screen picture, a real lock and sleep.
