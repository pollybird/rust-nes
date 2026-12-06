# rust-nes — a NES (Famicom) emulator written in Rust

English | [简体中文](README_ZH_CN.md)

A from-scratch NES emulator with no external emulator core:

- **CPU**: Ricoh 2A03 (6502) — all official opcodes plus the common unofficial families (LAX/SAX/DCP/ISC/SLO/RLA/SRE/RRA/ARR/ANC, etc.), binary ADC/SBC (the 2A03 ignores the decimal flag), NMI/IRQ/JAM handling
- **PPU**: 2C02 scanline renderer — background scrolling, sprites (8x8 / 8x16, priority, overflow and sprite-0 hit flags), palettes, grayscale/emphasis, vblank NMI, OAM DMA
- **APU**: two pulse channels + triangle + noise, envelopes/sweep, 240 Hz / 120 Hz frame sequencer (output via cpal; DMC is not synthesized, a known simplification)
- **ROM loading**: iNES and NES 2.0 header parsing; strict validation of trainer/PRG/CHR lengths; NES 2.0 linear and exponent size encodings, PRG RAM size; trainers are loaded at `$7000-$71FF`. Headerless raw PRG dumps are treated as NROM
- **Mappers**: 0 (NROM), 1 (MMC1), 2 (UxROM), 3 (CNROM), 4 (MMC3/MMC6), 7 (AxROM), 9 (MMC2), 11 (Color Dreams), 21 (VRC4a/VRC4c), 23 (VRC2/VRC4), 64 (RAMBO-1), 66 (MN3065), 67 (Sunsoft-3), 69 (FME-7), 73 (VRC3), 87 (J87) — covering the boards used by the local test collection. Unsupported mappers fail with a clear error instead of a black screen
- **Battery saves**: SRAM is written back automatically to `<rom>.nes.sram`
- **Launcher**: start without arguments to pick a ROM folder and browse every game in it; select one to play, `Esc` returns to the list
- **P1/P2 input settings**: press **F1** in the window to open the settings screen, per player:
  - switch input device: `KEYBOARD` / `GAMEPAD`
  - choose the gamepad index (when several are connected)
  - rebind A/B/SELECT/START/UP/DOWN/LEFT/RIGHT individually (press a key or a pad button to capture)
  - toggle audio
  - changes are saved automatically to `~/rust-nes-config.json`
- **Gamepads**: gilrs support for common XInput / DirectInput / HID pads on Linux, Windows and macOS

## Building

Requires Rust 1.75+ (latest stable toolchain recommended). The same on every platform:

```bash
cargo build --release
```

### Linux

Besides the compiler you need the X11 / audio / gamepad development libraries:

```bash
# Debian/Ubuntu
sudo apt install -y libx11-dev libxcursor-dev libxrandr-dev libxi-dev \
  libxxf86vm-dev libudev-dev libasound2-dev pkg-config
```

```bash
# Fedora
sudo dnf install -y libX11-devel libXcursor-devel libXrandr-devel libXi-devel \
  libXxf86vm-devel systemd-devel alsa-lib-devel
```

Output: `target/release/rust-nes`. Fullscreen (`Ctrl+Enter`) uses X11 EWMH and only works in a Linux/X11 session.

### Windows

1. Install Rust with [rustup](https://rustup.rs) and select `stable-x86_64-pc-windows-msvc` as the default toolchain.
2. Install Visual Studio Build Tools and select "Desktop development with C++" (provides the linker and Windows SDK).
3. No extra system libraries are needed: the window uses Win32/GDI, audio uses WASAPI and gamepads use XInput.

```powershell
cargo build --release
# output: target\release\rust-nes.exe
```

Config and SRAM paths: the config is written to `%USERPROFILE%\rust-nes-config.json` (environments that set `HOME`, such as Git Bash, write it under `HOME`); SRAM files live next to the ROM. Fullscreen with `Ctrl+Enter` is not supported on Windows yet.

### macOS

1. Install the Xcode Command Line Tools: `xcode-select --install` (provides clang and the system framework headers), or install the full Xcode.
2. Both Apple Silicon and Intel are supported. No extra libraries such as SDL/ALSA are needed: the window uses Cocoa, audio uses CoreAudio and gamepads use IOKit/GameController.
3. Chinese game and directory names are rendered with the system PingFang font.

```bash
cargo build --release
# output: target/release/rust-nes
```

Fullscreen with `Ctrl+Enter` is not supported on macOS yet.

### Optional features

```bash
cargo build --release --no-default-features              # keyboard only + mute (no cpal/gilrs dependency)
cargo build --release --features gamepad                 # keyboard + gamepad
cargo build --release --no-default-features --features gamepad,audio
```

## Running

```bash
./target/release/rust-nes                     # launcher: pick a ROM folder → game list → play
./target/release/rust-nes "Super Mario Bros.nes"   # start a specific image directly
```

Started without arguments, the emulator shows a three-screen launcher:

1. **Folder picker**: `↑/↓` to move, `Enter` to open a directory, move to `[USE THIS FOLDER]` and press `Enter` to confirm; `Esc` to quit.
2. **Game list**: scans all `.nes` files (case-insensitive) in the chosen folder and sorts them by name; `↑/↓` to select, `Enter` to play, `D` to pick another ROM folder, `Esc` to quit.
3. **In game**: press `Esc` to return to the game list (SRAM is saved automatically); the emulator does not exit.

The chosen folder is stored in `~/rust-nes-config.json`, so the next launch goes straight to the game list. File and directory names may contain Chinese (rendered with a system CJK font; if no CJK font is available, those glyphs are shown as blank).

Hotkeys:

| Key | Action |
|-----|--------|
| F1 | Open/close settings (P1/P2 bindings, keyboard/gamepad, audio, fullscreen) |
| Ctrl+Enter | Toggle fullscreen |
| F2 | Reset |
| F3 | Pause/resume |
| Esc | In settings: close; in game: return to the game list (SRAM saved); in the list: quit |

In the settings screen: `↑/↓` to move, `←/→` to change an option, `Enter` to start capturing a binding (press any key or pad button to finish, `Esc` to cancel).

Default bindings: P1 = arrow keys + `Z/X` (B/A) + `Tab/Enter` (Select/Start); P2 = `WASD` + `G/H` + `F/T`. Default gamepad layout = D-pad + South/East + Select/Start.

## Project layout

```
src/
  main.rs      window main loop, settings UI, audio stream, gamepad polling
  console.rs   bus/memory map, OAM DMA, controllers, frame-sync loop
  cpu.rs       6502 core (with unit tests)
  ppu.rs       2C02: timing, rendering, registers
  apu.rs       2A03 APU: four channels + frame sequencer + sample ring
  mapper.rs    Mappers 0/1/2/3/4/7/9/11/21/23/64/66/67/69/73/87
  rom.rs       iNES / NES 2.0 parsing
  config.rs    key binding data + serialization + key/gamepad-button name tables
  font.rs      8x8 bitmap font + system CJK font rasterization (launcher/settings UI)
```

## Known limitations (honest list)

- "Every NES image": compatibility is measured, not guessed — all 85 ROMs in the local test collection boot and render at 2400 frames (see the compatibility table), and the 16 supported mappers cover the common boards (the sample is concentrated in mappers 0/1/2/4, so this is not a market-share claim). Rare boards such as MMC5, VRC6/VRC7, Sunsoft 5B audio and BP/Sun City are not implemented; loading one reports "unsupported mapper" instead of hanging.
- NMI edge timing: the vblank NMI is deferred by two instruction polls (roughly 4-8 CPU cycles) so `$2002` polling loops can observe the flag. This is a documented scheduling workaround, not cycle-exact hardware timing; the intended fix is to align the PPU to the CPU cycle at instruction start.
- The APU does not synthesize the DMC channel (sampled voices/bass in some games are missing); the audio mixer is a simplified model.
- ROM parsing only extracts the standard iNES/NES 2.0 header fields; standard headers do not contain a game title, so the launcher still shows file names. The NES 2.0 CHR RAM size field is not fully wired into mapper allocation yet.
- Rendering is scanline-granular: mid-scanline scroll/color changes (fine per-scanline IRQ splits) do not take effect; per-line IRQ splits work.
- Sprite-0 hit and overflow flags use approximate timing.
- PALETTE output is not precisely calibrated (a built-in approximate NTSC palette is used).

## Tests / self-check

```bash
cargo test        # 56 unit tests: CPU opcodes/interrupts/page crossings, PPU vblank+NMI/scroll registers/sprite Y offset, MMC1 serial, MMC3/MMC2 slots and IRQ, VRC2/VRC3/VRC4 banking and IRQ, J87/Sunsoft-3/FME-7/RAMBO-1, etc.
cargo run --release -- --smoke   # headless end-to-end check: boot a synthetic ROM → PPU draws → 30 vblank frames
```

## Compatibility test

A headless batch test over **85 ROMs** from the local collection, driven by [`examples/probe.rs`](examples/probe.rs): each ROM runs 2400 frames and the harness records whether it boots and renders stably. Run it with `cargo run --release --example probe -- <rom>...` (set `PROBE_FRAMES` to change the frame count).

| Mapper | Games | Booted | Notes |
|-------:|------:|-------:|-------|
| 0 NROM | 21 | 21 | |
| 1 MMC1 | 11 | 11 | |
| 2 UxROM | 13 | 13 | |
| 3 CNROM | 4 | 4 | includes "Tetris" (DiskDude!-corrupted header, correctly detected as CNROM) |
| 4 MMC3 | 27 | 27 | |
| 7 AxROM | 1 | 1 | Battletoads (sprite-0 split) |
| 21 VRC4a/VRC4c | 1 | 1 | Konami Wai Wai World 2 |
| 23 VRC2/VRC4 | 2 | 2 | Contra, Boku Dracula-kun |
| 64 RAMBO-1 | 1 | 1 | Off-Road Bike |
| 66 GNROM | 1 | 1 | |
| 69 FME-7 | 1 | 1 | Batman |
| 73 VRC3 | 1 | 1 | Salamander |
| 87 J87 | 1 | 1 | The Goonies |
| **Total** | **85** | **85** | **0 crashes, 0 unsupported** |

All 85 ROMs boot and render. Battletoads (Mapper 7, AxROM) previously spun on `BIT $2002 / BVC` waiting for a sprite-0 hit; it exposed two PPU bugs that are now fixed. First, the second `$2005` write was putting `val & 1` into the nametable bit and leaving fine Y (bits 12-14 of `t`) unchanged, so vertical scroll — and therefore the background position under the sprite-0 marker — drifted by up to 7 scanlines. Second, sprites were drawn one scanline too high: hardware delays sprite data by one scanline, so a sprite with OAM Y=10 first appears on line 11, not line 10. Mapper 67 (Sunsoft-3) is implemented as well, but the collection contains no genuine Sunsoft-3 board; the file named "Tetris" had header bytes 7-15 overwritten with `DiskDude!` by an old tool and is really a CNROM game, which the emulator now detects automatically.

The test also fixed three black-screen cases caused by a race between NMI and `$2002` polling (Castlevania-like "Red Fortress", "Nanjing Penguin" and "Billiards"), and added Mapper 21, 23, 64, 67, 69, 73 and 87 support.

> Results depend on the specific ROM dumps and mapper variants; "Booted" above means the game passed its boot self-checks and renders a stable picture.

## License

This project is released under the **GNU General Public License v3.0** (that version only, not "or later"). The full license text is in [LICENSE](LICENSE).

You are free to use, modify and redistribute this project, but modified versions must also be open-sourced under GPLv3.
