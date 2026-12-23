# SLAB

A light wallpaper player for Windows 10 and 11 that plays your Wallpaper Engine library. Written in Rust, with its own Direct3D 11 renderer and its own interface.

**[Download SlabSetup.exe](https://github.com/floopcsbusiness/slab/releases/latest/download/SlabSetup.exe)**

![The SLAB window with a grid of wallpapers](docs/slab.png)

SLAB is an independent project. It is not made by, affiliated with or endorsed by Wallpaper Engine, its developers or Valve. It contains none of their code or artwork.

## You need

- Windows 10 or 11, 64 bit
- [Wallpaper Engine](https://store.steampowered.com/app/431960/Wallpaper_Engine/), bought and installed in Steam. SLAB reads its files where they are. Wallpaper Engine does not have to run.

## Install

1. Download `SlabSetup.exe` and open it.
2. Windows warns that it does not know the program, because the file is not signed. Choose **More info**, then **Run anyway**.
3. Click **OK**.

It installs for your user only and needs no administrator. To remove it, use the list of apps in the Windows settings.

## What it does

- Plays scenes, videos, web pages and presets on every screen: separate, stretched or cloned
- Your own PNG and JPEG pictures: put them in `Pictures\SLAB Wallpapers`, or a folder you choose under Settings, Folders, and they are in the library. Folders in there become folders in the library
- Library with search, tags, folders, favorites, and settings for each wallpaper
- Playlists with a timer and 27 transitions
- Pauses, mutes or stops when a game or a maximized window is in front, on battery, or when the screen is off
- Quick switcher on `Ctrl+Alt+S`, and a search box on `Ctrl+Alt+F`
- Editor for scenes
- Four styles (Slab, Rail, Cover, Terminal), Rail with its own colors for background, cards and accent, Cover with the colors of your wallpaper, ten themes and a maker for your own
- Screensaver, tray icon and hotkeys

The window is a separate program from the player, so closing it frees its memory. On first start SLAB copies your current wallpaper, options and playlists from Wallpaper Engine and never changes its settings.

Not every scene looks exactly like the original. Application (`.exe`) wallpapers and RGB lighting are not supported.

## Good to know

- **Workshop page:** while it is open, SLAB talks to Steam under the app number of Wallpaper Engine, so Steam may show Wallpaper Engine as running. If you do not want that, leave that page closed. Nothing else needs it.
- **Updates:** when the window opens, SLAB asks GitHub whether there is a newer release. It sends nothing about you and installs nothing until you click. You can switch it off under Settings, Help.
- SLAB collects nothing. Web wallpapers can load things from the internet, as they do in Wallpaper Engine.

## Build it yourself

You need [Rust](https://rustup.rs) with the MSVC toolchain.

```
cargo build --release
cargo test --workspace
make-setup.cmd
```

`make-setup.cmd` builds everything and packs it into `SlabSetup.exe`. [PLAN.md](PLAN.md) explains how the code is laid out.
