# Retro Player

A small, retro-styled video player for Windows, written in Rust. It draws its own interface with plain Win32 and uses [libmpv](https://mpv.io) for playback.

## Features

- Opens videos straight from Explorer
- Pixel-style title bar and controls
- Clickable, draggable seek and volume bars
- Fullscreen with auto-hiding controls
- Hardware video decoding where available

## Requirements

- Windows 10 or 11
- [Rust](https://rustup.rs), with the Visual Studio C++ build tools
- `libmpv-2.dll`, from the `mpv-dev-x86_64` archive in [shinchiro's Windows builds](https://github.com/shinchiro/mpv-winbuild-cmake/releases)

## Build

```powershell
cargo build --release
```

Copy `libmpv-2.dll` into `target\release`, next to `retro-player.exe`. You can move both files together to any folder.

## Use

Right-click a video, choose **Open with**, browse to `retro-player.exe` and set it to always be used. Opening the program on its own only shows a reminder to do this.

| Input | Action |
|---|---|
| Space | Play or pause |
| Left / Right | Seek 5 seconds |
| Up / Down | Volume |
| [ / ] | Slower or faster |
| F or double-click the video | Fullscreen |
| Esc | Leave fullscreen, or close |

## Troubleshooting

If the program reports that `libmpv-2.dll` was not found, check that it is in the same folder as the exe. Startup steps are recorded in `startup.log` in that folder.

## Credits

Playback by [mpv](https://mpv.io). The [Silkscreen](https://fonts.google.com/specimen/Silkscreen) font is used under the SIL Open Font License (see `assets/OFL.txt`).
