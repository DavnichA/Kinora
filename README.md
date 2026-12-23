<p align="center">
  <img src="assets/icon-256.png" width="128" alt="Kinora icon">
</p>

<h1 align="center">Kinora</h1>

<p align="center">
  A modern desktop video player for <b>macOS, Windows and Linux</b>, written in Rust.<br>
  HDR10, HDR10+, HLG and Dolby Vision, and casting to TVs over Wi-Fi.
</p>

---

## Features

- **Plays almost everything**: MKV, MP4, MOV, WebM, AVI, TS and more; H.264, HEVC, AV1, VP9, ProRes … (playback by [libmpv](https://mpv.io)), with hardware decoding.
- **Shows what you are watching**: a coloured badge for **HDR10, HDR10+, HLG and Dolby Vision** (with its profile), next to resolution, codecs and sound format. HDR videos are also announced when they start.
- **Real HDR output** on HDR displays: macOS (XDR and HDR monitors), Windows 10/11 with "Use HDR" on, Linux on Wayland (KDE Plasma 6, GNOME 48 and newer).
- **Casting to TVs**: Chromecast / Google TV and DLNA (LG, Samsung, Sony, Philips …). Files the TV cannot play are converted on the fly.
- **Video, audio and subtitle settings** in one panel: tracks, aspect ratio, crop, rotation, speed, deinterlacing, picture adjustments, 10-band equaliser, delays, second subtitles, subtitle font, colours and position.
- Queues the rest of the folder, continues where you stopped, playback speed, frame stepping.
- **10 interface languages**: English, Русский, Українська, Español, Français, Deutsch, Português, Italiano, 中文, 日本語.

## Download

Installers for every platform are attached to each
[GitHub Release](../../releases/latest):

| Platform | File | Notes |
|---|---|---|
| macOS (Apple Silicon) | `Kinora-x.y.z-macos-arm64.dmg` | macOS 15 or newer; drag **Kinora** to *Applications* |
| macOS (Intel) | `Kinora-x.y.z-macos-x86_64.dmg` | macOS 15 or newer; drag **Kinora** to *Applications* |
| Windows 10/11 | `Kinora-x.y.z-windows-x64-setup.exe` | Installer; a portable `.zip` is also provided |
| Linux (Debian/Ubuntu) | `kinora_x.y.z_amd64.deb` | `sudo apt install ./kinora_*.deb` |
| Linux (other) | `Kinora-x.y.z-linux-x86_64.tar.gz` | Needs libmpv; ffmpeg for casting |

> **The builds are not code-signed**, so the operating system shows a warning on first launch:
> - **macOS:** the first launch is blocked with "Apple could not verify…". Click **Done**, then open
>   *System Settings → Privacy & Security*, scroll down and press **Open Anyway** next to Kinora.
>   Or, once, in Terminal: `xattr -dr com.apple.quarantine /Applications/Kinora.app`
> - **Windows:** SmartScreen → *More info* → *Run anyway*.

## HDR support

| Format | macOS | Windows | Linux (Wayland) |
|---|---|---|---|
| HDR10, HLG | HDR | HDR | HDR |
| HDR10+ | HDR, without per-scene metadata | HDR with metadata | HDR, without per-scene metadata |
| Dolby Vision 7, 8 | HDR, from the compatible base layer | HDR with Dolby Vision metadata | HDR, from the compatible base layer |
| Dolby Vision 5 | HDR, colours converted by the app, without per-scene trims | HDR with Dolby Vision metadata | as on macOS |

On an SDR display, on X11 (which has no HDR) and when HDR is switched off in the system, the picture is converted to SDR.
On Windows and Linux switch HDR on in the system settings before starting Kinora. If the HDR picture misbehaves,
start the app with the environment variable `KINORA_INLINE_VIDEO=1` to use the ordinary output.
HDR output on Windows and Linux is new and has not been tested on real HDR displays yet.

When casting the original file, the TV receives all metadata and handles it itself.

## Casting

Open a video, click the TV icon and choose a device. The computer and the TV must be on the same network,
and the firewall must allow incoming connections to Kinora. The app tries, in this order:

1. the original file;
2. the original picture in another container with the sound converted to AAC;
3. conversion to H.264 1080p (HDR becomes SDR).

Old formats (DivX, MPEG-4 and MJPEG clips) are converted first, because TVs tend to play them badly. Short videos are
converted completely before they start, which takes seconds and makes seeking instant; long ones are converted while playing.
If the picture stutters on a weak Wi-Fi, choose 1080p or 720p in the casting panel.

Steps 2 and 3 need ffmpeg. The video is served only to someone who knows its random address, and only while casting.
AirPlay is not supported.

## Keyboard shortcuts

| Key | Action |
|---|---|
| `Space` | Play / pause |
| `←` / `→` | Seek ∓5 s |
| `↑` / `↓` | Volume |
| `F`, double click | Fullscreen |
| `M` | Mute |
| `P` / `N` | Previous / next video |
| `[` / `]` | Slower / faster |
| `,` / `.` | Previous / next frame |
| `I` | Video information |
| `V` / `A` / `S` | Video / audio / subtitle settings |

## Build from source

You need a recent stable [Rust toolchain](https://rustup.rs/) and libmpv, which is loaded when the app starts.

| OS | Playback engine |
|---|---|
| macOS | `brew install mpv` |
| Debian / Ubuntu | `sudo apt install libmpv2 ffmpeg pkg-config libxkbcommon-dev libwayland-dev libx11-dev libgl1-mesa-dev` (`libmpv1` on 22.04) |
| Windows | put `libmpv-2.dll` ([mpv-dev builds](https://github.com/zhongfly/mpv-winbuild/releases)) and `ffmpeg.exe` next to `kinora.exe` |

```bash
cargo run --release -- video.mkv
```

`KINORA_LIBMPV` points to a libmpv in another place. `cargo test` checks casting against simulated TVs;
`cargo test -- --ignored --nocapture finds_tvs` lists the real ones on your network.

### Packaging

| Target | Command |
|---|---|
| macOS `.dmg` | `packaging/macos/build-dmg.sh` (self-contained: includes libmpv and ffmpeg) |
| Linux `.deb` | `cargo install cargo-deb && cargo build --release && cargo deb --no-build` |
| Windows installer | copy `libmpv-2.dll` and `ffmpeg.exe` to `target\release`, then `iscc /DAppVersion=0.1.0 packaging\windows\kinora.iss` |

Pushing a tag such as `v0.1.0` to GitHub builds all of them, see [`release.yml`](.github/workflows/release.yml).
The macOS app needs at least the macOS version of the machine it was built on.

## Data and settings

| OS | Location |
|---|---|
| macOS | `~/Library/Application Support/kinora/` |
| Windows | `%APPDATA%\kinora\` |
| Linux | `~/.config/kinora/` |

Set `KINORA_CONFIG_DIR` to use a different folder.

## License

Kinora's own code: [MIT](LICENSE) © 2026 DavnichA.
The packaged builds include mpv, FFmpeg and their libraries, which are under the GPL / LGPL, so redistributing a package
has to follow those licences.
