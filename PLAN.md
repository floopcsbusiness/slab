# SLAB

An original wallpaper player for Windows, in Rust, that plays the Wallpaper Engine (WE) library already on this PC. It has its own name, interface, icons and code. No WE code or files are copied: SLAB reads the installed WE folder in place, so WE has to stay installed in Steam. It does not have to run.

Status: **built, version 1.8.0** (December 2026).

## What it does

- Plays scenes, videos, web pages and presets, on every screen: separate, stretched or cloned.
- PNG and JPEG files from a folder that is watched (`Pictures\SLAB Wallpapers`, or another one under Settings, Folders). A picture is a wallpaper whose key in the settings is the file instead of a folder; subfolders show up as folders in the library without being written to the settings. It is drawn once, and is only as large in memory as the screen needs it.
- Library with search, tags, folders, sorting and favorites; settings for each wallpaper.
- Workshop: browse, subscribe, unsubscribe.
- Playlists with timer, order and 27 transitions.
- Rules for pausing, muting or stopping: focused, maximized or full screen window, sound, battery, screen asleep, single programs.
- After five minutes of standing still a wallpaper keeps only its last picture and gives the rest of its memory back. It loads anew behind that picture when it may run again or a setting changes. Videos go on where they stopped; scenes and web pages start from the beginning, but keep what they stored.
- Reacts to sound and mouse, shows the playing song.
- Editor for scenes, with all 57 effects. Publishing is left to WE ("Edit in Wallpaper Engine" button).
- Quick switcher (`Ctrl+Alt+S`): a small window with search, sorting and the cards. Its own process (`--switch`), gone when closed. Arrow keys and pointer share one highlight.
- Search box (`Ctrl+Alt+F`): type a name, Enter shows the wallpaper. Its own process (`--search`) and see-through window (`ui/search.rs`). Names that start with the words come first, then words in the name, then tags. What the library hides stays hidden. Settings from before get the hotkey once, unless it is taken.
- Themes (Settings, Look): five dark and five light ones, an accent color of your own, and a maker for new ones (background, text, accent; the rest follows from these). Dark, light or like Windows picks between the chosen dark and light theme. Every style has them, and remembers its own two and its accent (`Wear` in `settings.rs`); the themes someone made are there in all. Rail, Cover and Terminal start with colors of their own, listed first.
- Styles (Settings, Look): Slab, Rail (like a game launcher), Cover (like a music player) and Terminal (green on black or on pale green, Consolas, scanlines). Each has its own controls, hover, focus and selection, drawn in `ui/kit.rs` with the shapes in `ui/look.rs`; the colored offset shadow is only in Slab. Rail and Cover have round corners, Segoe UI and flat buttons (`soft` in `ui/kit.rs`). There was a style Minimal until 1.7.0; whoever still has it gets Rail. Terminal: light and dark swap from the left, `>` and corner brackets, `[x]` switches, meters of blocks, movement in steps. Rail: a bar at the top and icons down the left edge around a page with a round corner, cards, filters on the right (`rail` in `ui/themes.rs` makes the colors from the three of a theme and keeps the text readable). Cover (`ui/cover.rs`): the preview of the wallpaper on the chosen screen is shrunk to 64 by 36 pixels and blurred once, when the wallpaper changes, and the graphics card draws it large behind the window. The palette comes from it, unless a theme is chosen, which it then only shines through, and every pixel is moved until text can be read on it. What is on stands above the list; its details open with Options.
- Changing the style, the theme or dark and light takes 1.4 seconds, or 0.4 to 4 with the slider under Look: the window falls apart into particles from where it was clicked, they gather in a glowing ball, it bursts, and every particle lands in the new window (`ui/burst.rs`, all on the graphics card). Clicks do nothing meanwhile. A switch under Look turns it off, and without movement it is off too.
- In Slab, icons scatter into pixels and gather into the next one when a state changes, and scatter once when a plain icon button is clicked (`morph` in `kit.rs`, from the user's own website). Rail and Cover have smooth icons that fade over (`ui/smooth.rs`), Terminal writes the new one line by line. Nothing moves on its own, and `Movement in this window` switches it off.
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
| `--search` | Search box |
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

The first time the window opens after an update, `ui/news.rs` shows what changed since the version seen last (`general.seen`), from `CHANGELOG.md`, which is built into the program. New users do not see it. A test fails when `CHANGELOG.md` has no part for the version in `Cargo.toml`.

To release: write what is new for users into `CHANGELOG.md` under the new version, raise `version` in `Cargo.toml`, commit, run `make-setup.cmd`, push, and make a release with the tag `v<version>`, the same words as in `CHANGELOG.md`, and `SlabSetup.exe` in it. The names have to be exactly these.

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
| Interface open, idle | 0.02%, about 1% while the chosen wallpaper has an animated preview, 27 to 32 MB | 17 to 21%, 262 MB |

Version 1.2.0 against 1.1.0 at 2560x1440 and 60 fps. At 30 fps it is about half the processor time and the same memory, except for videos, which have their own frame rate:

| | 1.1.0 | 1.2.0 |
|---|---|---|
| 4K scene whose script turns hundreds of bones | 97%, 47 MB | 23%, 30 MB |
| Scene with many 3D models | 13.7%, 100 MB | 13.5%, 39 MB |
| Light scene | 3.3%, 21 MB | 3.4%, 20 MB |
| Particles | 8.8%, 26 MB | 8.7%, 26 MB |
| Scenes with scripts and text | 6.3 to 9.0%, 18 to 29 MB | the same |
| Video, 4K video | 1.9%, 43 MB and 3.1%, 69 MB | the same |
| Web page | about 12%, 115 to 135 MB | the same |
| Any of them paused | about 0.05%, same memory | the same for five minutes, then 12 to 34 MB |
| Interface, pointer on a second animated preview | 115% | 2.3% |

Memory is the private working set, what really is in RAM for this program alone. The private bytes Task Manager can show are far higher, because graphics drivers reserve room they never fill. About 20 MB is the floor once Direct3D runs.

## Not tested

Several real monitors, lock screen picture, a real lock and sleep.
