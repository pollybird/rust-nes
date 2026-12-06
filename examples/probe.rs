//! Headless boot probe.
//!
//! Loads ROMs, runs a fixed number of frames without opening a window, and
//! reports whether each one produced a non-black picture. Panics during
//! emulation are caught and reported as FAIL instead of aborting the run.
//!
//! Usage:
//!   cargo run --release --example probe -- <rom> [<rom> ...]

#![allow(dead_code)]

#[path = "../src/apu.rs"]
mod apu;
#[path = "../src/console.rs"]
mod console;
#[path = "../src/cpu.rs"]
mod cpu;
#[path = "../src/mapper.rs"]
mod mapper;
#[path = "../src/ppu.rs"]
mod ppu;
#[path = "../src/rom.rs"]
mod rom;

use console::Console;
use rom::Rom;
use std::panic::{catch_unwind, AssertUnwindSafe};

/// Frames to emulate before sampling the framebuffer. Enough for reset code,
/// title screens and most demo loops to have drawn something. Override with
/// `PROBE_FRAMES=<n>` for slow-booting games.
const FRAMES: usize = 900;

fn frames() -> usize {
    std::env::var("PROBE_FRAMES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(FRAMES)
}

struct Stats {
    mapper: u16,
    nonblack: usize,
    pal0: u8,
    pc: u16,
    ctrl: u8,
    mask: u8,
}

fn main() {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    if paths.is_empty() {
        eprintln!("usage: probe <rom> [<rom> ...]");
        std::process::exit(2);
    }

    // Real panics are interesting only as a verdict; keep the output tidy.
    std::panic::set_hook(Box::new(|_| {}));

    let (mut ok, mut black, mut fail) = (0usize, 0usize, 0usize);
    for path in &paths {
        let name = std::path::Path::new(path)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| path.clone());

        match catch_unwind(AssertUnwindSafe(|| probe_one(path))) {
            Ok(Ok(st)) if st.nonblack == 0 => {
                black += 1;
                println!(
                    "BLACK m={:<3} nonblack=0 pal={:02X} pc={:04X} ctrl={:02X} mask={:02X} {}",
                    st.mapper, st.pal0, st.pc, st.ctrl, st.mask, name
                );
            }
            Ok(Ok(st)) => {
                ok += 1;
                println!(
                    "OK    m={:<3} nonblack={:<6} pal={:02X} pc={:04X} ctrl={:02X} mask={:02X} {}",
                    st.mapper, st.nonblack, st.pal0, st.pc, st.ctrl, st.mask, name
                );
            }
            Ok(Err(e)) => {
                fail += 1;
                println!("FAIL  {} ({})", name, e);
            }
            Err(_) => {
                fail += 1;
                println!("FAIL  {} (panic)", name);
            }
        }
    }

    println!(
        "\ntotal {}: OK {} / BLACK {} / FAIL {}",
        ok + black + fail,
        ok,
        black,
        fail
    );
    let _ = std::panic::take_hook();
}

fn probe_one(path: &str) -> Result<Stats, String> {
    let rom = Rom::load(path)?;
    let mapper = rom.info.mapper;
    let mut console = Console::new(rom)?;
    // Without reset the CPU never reads the reset vector and stays at PC=0.
    console.reset();
    for _ in 0..frames() {
        console.run_frame();
    }
    let nonblack = console
        .framebuffer()
        .iter()
        .filter(|p| **p & 0x00FF_FFFF != 0)
        .count();
    if std::env::var_os("PROBE_DUMP").is_some() {
        let pc = console.cpu.pc;
        let bytes: Vec<u8> = (0..16)
            .map(|i| console.mapper.prg_read(pc.wrapping_add(i)))
            .collect();
        eprintln!(
            "dump pc={:04X}: {}",
            pc,
            bytes
                .iter()
                .map(|b| format!("{:02X}", b))
                .collect::<Vec<_>>()
                .join(" ")
        );
        eprintln!(
            "dump regs: a={:02X} x={:02X} y={:02X} sp={:02X} p={:02X}",
            console.cpu.a, console.cpu.x, console.cpu.y, console.cpu.sp, console.cpu.p
        );
        let oam_y: Vec<u8> = (0..64).map(|i| console.ppu.oam[i * 4]).collect();
        let visible = oam_y.iter().filter(|y| **y < 240).count();
        eprintln!(
            "dump ppu: status={:02X} oam_visible={} oam0=[{:02X},{:02X},{:02X},{:02X}]",
            console.ppu.status,
            visible,
            console.ppu.oam[0],
            console.ppu.oam[1],
            console.ppu.oam[2],
            console.ppu.oam[3]
        );
    }
    Ok(Stats {
        mapper,
        nonblack,
        pal0: console.ppu.pal[0],
        pc: console.cpu.pc,
        ctrl: console.ppu.ctrl,
        mask: console.ppu.mask,
    })
}
