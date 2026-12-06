//! Cartridge mappers: board logic for PRG/CHR banking, mirroring, IRQ.
//!
//! Supported boards: 0 NROM, 1 MMC1, 2 UxROM, 3 CNROM, 4 MMC3/MMC6, 7 AxROM,
//! 9 MMC2 (approx), 11 Color Dreams, 66 MN3065. Unsupported mappers return a
//! clear error at load time instead of silently mis-emulating.

use crate::rom::Rom;

pub trait Mapper {
    /// CPU $8000-$FFFF
    fn prg_read(&mut self, addr: u16) -> u8;
    fn prg_write(&mut self, addr: u16, val: u8);
    /// PPU $0000-$1FFF
    fn chr_read(&mut self, addr: u16) -> u8;
    fn chr_write(&mut self, addr: u16, val: u8);
    /// 0 = horizontal, 1 = vertical, 2 = pass raw (4-screen or mapper-managed)
    fn mirroring(&self) -> u8;
    /// Override which physical VRAM nametable (0..3) the PPU should use for a
    /// raw nametable index; x_right tells whether the fetch is on the right
    /// screen half (used by MMC2/4-style latch boards). `None` means the board
    /// does not override and the PPU should apply `mirroring()`.
    fn name_table(&self, _raw: u8, _x_right: bool) -> Option<u8> {
        None
    }
    fn sram_enabled(&self) -> bool {
        true
    }
    fn irq_active(&self) -> bool {
        false
    }
    fn irq_ack(&mut self) {}
    /// Called once per visible scanline (0..239)
    fn scanline(&mut self, _line: u16) {}
    /// Called once per executed instruction with the CPU cycles it consumed.
    /// Cycle-based IRQ counters (VRC4) use this.
    fn cpu_cycle(&mut self, _cycles: u32) {}
    /// Optional mapper-managed read in the $6000-$7FFF window (e.g. a CHR
    /// bank register that is written through the PRG-RAM area).
    fn prg_ram_read(&mut self, _addr: u16) -> Option<u8> {
        None
    }
    /// Optional mapper-managed write in the $6000-$7FFF window. Returning
    /// true means the write was handled and the console should keep its own
    /// SRAM untouched.
    fn prg_ram_write(&mut self, _addr: u16, _val: u8) -> bool {
        false
    }
    /// PPU palette-space access, for MMC2/4 latching
    fn palette_access(&mut self, _addr: u16, _read: bool) {}
}

/// Helper: mirror a bank index into a rom of given size (unused today).
#[allow(dead_code)]
#[inline]
fn mirrored_offset(bank_addr: usize, rom: &[u8]) -> usize {
    if rom.is_empty() {
        0
    } else {
        bank_addr % rom.len()
    }
}

// ============================ NROM (0) =============================

pub struct Nrom {
    pub prg: Vec<u8>,
    pub chr: Vec<u8>, // ROM or 8KB RAM
    pub mir: u8,
}

impl Nrom {
    pub fn new(rom: &Rom) -> Self {
        let mir = if rom.info.mirroring_vertical { 1 } else { 0 };
        let chr = if rom.chr.is_empty() { vec![0u8; 8192] } else { rom.chr.clone() };
        Nrom { prg: rom.prg.clone(), chr, mir }
    }
    pub fn default_nrom() -> Self {
        Nrom { prg: vec![0; 16384], chr: vec![0; 8192], mir: 0 }
    }
}

impl Mapper for Nrom {
    fn prg_read(&mut self, addr: u16) -> u8 {
        let a = (addr - 0x8000) as usize;
        if self.prg.len() == 0x8000 {
            self.prg[a]
        } else {
            self.prg[a % self.prg.len()]
        }
    }
    fn prg_write(&mut self, _a: u16, _v: u8) {}
    fn chr_read(&mut self, addr: u16) -> u8 {
        self.chr[(addr & 0x1FFF) as usize % self.chr.len().max(1)]
    }
    fn chr_write(&mut self, addr: u16, val: u8) {
        let i = (addr & 0x1FFF) as usize;
        if self.chr.len() == 8192 {
            self.chr[i] = val;
        }
    }
    fn mirroring(&self) -> u8 {
        self.mir
    }
}

// ============================ MMC1 (1) =============================

pub struct Mmc1 {
    prg: Vec<u8>,
    chr: Vec<u8>, // rom or 8/16KB ram
    sram: Vec<u8>,
    bit_cnt: u8,
    shift: u8,
    ctrl: u8,
    prg_bank: u8,
    chr_bank0: u8,
    chr_bank1: u8,
}

impl Mmc1 {
    pub fn new(rom: &Rom) -> Self {
        Mmc1 {
            prg: rom.prg.clone(),
            chr: if rom.chr.is_empty() { vec![0u8; 8192] } else { rom.chr.clone() },
            sram: vec![0u8; 8192],
            bit_cnt: 0,
            shift: 0,
            ctrl: 0x0C, // SRAM enabled, default mirror
            prg_bank: 0,
            chr_bank0: 0,
            chr_bank1: 0,
        }
    }
    fn load_register(&mut self, addr: u16, val: u8) {
        match addr {
            0x8000..=0x9FFF => {
                self.ctrl = val;
            }
            0xA000..=0xBFFF => self.chr_bank0 = val & 0x1F,
            0xC000..=0xDFFF => self.chr_bank1 = val & 0x1F,
            0xE000..=0xFFFF => self.prg_bank = val & 0x0F,
            _ => {}
        }
    }
    fn prg_mode(&self) -> u8 {
        (self.ctrl >> 2) & 3
    }
}

impl Mapper for Mmc1 {
    fn prg_read(&mut self, addr: u16) -> u8 {
        let a = (addr - 0x8000) as usize;
        let prg_len = self.prg.len();
        if prg_len == 0 {
            return 0;
        }
        let off = match self.prg_mode() {
            // modes 0/1: 32K switching (low bit of the bank number ignored)
            0 | 1 => {
                let bank = (self.prg_bank as usize & 0xFE) * 0x4000;
                bank + a
            }
            // 16K fixed first at $8000, 16K switch at $C000
            2 => {
                if a < 0x4000 {
                    a
                } else {
                    self.prg_bank as usize * 0x4000 + (a - 0x4000)
                }
            }
            // 16K switch at $8000, last 16K fixed at $C000 (reset default)
            _ => {
                if a < 0x4000 {
                    self.prg_bank as usize * 0x4000 + a
                } else {
                    prg_len.saturating_sub(0x4000) + (a - 0x4000)
                }
            }
        };
        self.prg[off % prg_len]
    }
    fn prg_write(&mut self, addr: u16, val: u8) {
        if addr >= 0x8000 {
            if val & 0x80 != 0 {
                // serial reset: the value is not written, the shift register
                // is cleared and the PRG bank mode is forced to 3 (last bank
                // fixed at $C000)
                self.bit_cnt = 0;
                self.shift = 0;
                self.ctrl = (self.ctrl & !0x0C) | 0x0C;
                return;
            }
            self.shift = (self.shift >> 1) | ((val & 1) << 4);
            self.bit_cnt += 1;
            if self.bit_cnt == 5 {
                let v = self.shift;
                self.bit_cnt = 0;
                self.shift = 0;
                self.load_register(addr, v);
            }
        } else if addr >= 0x6000 && self.sram_enabled() {
            let i = (addr - 0x6000) as usize % self.sram.len();
            self.sram[i] = val;
        }
    }
    fn chr_read(&mut self, addr: u16) -> u8 {
        let a = (addr & 0x1FFF) as usize;
        if self.chr.len() <= 8192 {
            return self.chr[a % self.chr.len().max(1)];
        }
        if self.ctrl & 0x10 == 0 {
            // 8K mode
            let bank = (self.chr_bank0 as usize & 0xFE) * 0x2000;
            self.chr[bank % self.chr.len() + a % 0x2000]
        } else {
            // 4K mode
            if a < 0x1000 {
                let bank = self.chr_bank0 as usize * 0x1000;
                self.chr[bank % self.chr.len() + a]
            } else {
                let bank = self.chr_bank1 as usize * 0x1000;
                self.chr[bank % self.chr.len() + (a - 0x1000)]
            }
        }
    }
    fn chr_write(&mut self, addr: u16, val: u8) {
        let i = (addr & 0x1FFF) as usize;
        if self.chr.len() == 8192 {
            self.chr[i] = val;
        }
    }
    fn mirroring(&self) -> u8 {
        match self.ctrl & 3 {
            0 | 1 => 2, // single-screen, handled via name_table
            2 => 1,     // vertical
            _ => 0,     // horizontal
        }
    }
    fn name_table(&self, _raw: u8, _x_right: bool) -> Option<u8> {
        match self.ctrl & 3 {
            0 => Some(0), // one-screen lower
            1 => Some(1), // one-screen upper
            _ => None,    // vertical/horizontal handled by mirroring()
        }
    }
    fn sram_enabled(&self) -> bool {
        // The 5-bit serial register can only carry control bits 0-4, so there is
        // no reachable "PRG RAM disable" bit here; standard SxROM boards keep
        // PRG RAM enabled. The old `ctrl & 0x08` test read a PRG mode bit and
        // disabled saves whenever mode 0 or 2 was selected.
        true
    }
}

// ============================ UxROM (2) =============================

pub struct Uxrom {
    prg: Vec<u8>,
    chr: Vec<u8>, // usually 8KB CHR RAM
    bank: u8,
}

impl Uxrom {
    pub fn new(rom: &Rom) -> Self {
        Uxrom {
            prg: rom.prg.clone(),
            chr: if rom.chr.is_empty() { vec![0u8; 8192] } else { rom.chr.clone() },
            bank: 0,
        }
    }
}

impl Mapper for Uxrom {
    fn prg_read(&mut self, addr: u16) -> u8 {
        let a = (addr - 0x8000) as usize;
        if a < 0x4000 {
            let off = self.bank as usize * 0x4000 + a;
            self.prg[off % self.prg.len()]
        } else {
            self.prg[(self.prg.len() - 0x4000) + (a - 0x4000)]
        }
    }
    fn prg_write(&mut self, addr: u16, val: u8) {
        if addr >= 0x8000 {
            self.bank = val & 0x1F;
        }
    }
    fn chr_read(&mut self, addr: u16) -> u8 {
        self.chr[(addr & 0x1FFF) as usize % self.chr.len().max(1)]
    }
    fn chr_write(&mut self, addr: u16, val: u8) {
        if self.chr.len() == 8192 {
            self.chr[(addr & 0x1FFF) as usize] = val;
        }
    }
    fn mirroring(&self) -> u8 {
        if self.bank & 0x80 != 0 {
            0
        } else {
            1
        }
    }
}

// ============================ CNROM (3) =============================

pub struct Cnrom {
    prg: Vec<u8>,
    chr: Vec<u8>,
    bank: u8,
}

impl Cnrom {
    pub fn new(rom: &Rom) -> Self {
        Cnrom {
            prg: rom.prg.clone(),
            chr: if rom.chr.is_empty() { vec![0u8; 8192] } else { rom.chr.clone() },
            bank: 0,
        }
    }
}

impl Mapper for Cnrom {
    fn prg_read(&mut self, addr: u16) -> u8 {
        let a = (addr - 0x8000) as usize;
        let off = if self.prg.len() == 0x8000 { a } else { a % self.prg.len() };
        self.prg[off % self.prg.len()]
    }
    fn prg_write(&mut self, addr: u16, val: u8) {
        if addr >= 0x8000 {
            self.bank = val & 0x03;
        }
    }
    fn chr_read(&mut self, addr: u16) -> u8 {
        let a = (addr & 0x1FFF) as usize;
        if self.chr.len() == 8192 {
            self.chr[a]
        } else {
            let bank_addr = self.bank as usize * 0x2000;
            self.chr[(bank_addr + a) % self.chr.len()]
        }
    }
    fn chr_write(&mut self, _a: u16, _v: u8) {}
    fn mirroring(&self) -> u8 {
        0
    }
}

// ============================ MMC3 / MMC6 (4) =============================

pub struct Mmc3 {
    prg: Vec<u8>,
    chr: Vec<u8>,
    regs: [u8; 8],
    cmd: u8,
    chr_invert: bool,
    prg_swap: bool,
    prg_protect: bool,
    mir: u8,
    // IRQ
    counter: u8,
    latch: u8,
    enable: bool,
    irq_request: bool,
    is_mmc6: bool,
}

impl Mmc3 {
    pub fn new(rom: &Rom) -> Self {
        Mmc3 {
            prg: rom.prg.clone(),
            chr: if rom.chr.is_empty() { vec![0u8; 8192] } else { rom.chr.clone() },
            regs: [0; 8],
            cmd: 0,
            chr_invert: false,
            prg_swap: false,
            prg_protect: false,
            mir: if rom.info.mirroring_vertical { 1 } else { 0 },
            counter: 0,
            latch: 0,
            enable: false,
            irq_request: false,
            is_mmc6: rom.info.mapper == 121 || rom.info.submapper == 1 && rom.info.mapper == 4,
        }
    }
    fn prg_at(&self, bank8k: usize) -> usize {
        let b = bank8k;
        b.wrapping_mul(0x2000)
    }
    fn read_prg_slot(&self, slot: usize, offset: usize) -> u8 {
        // slot: 0=$8000, 1=$A000, 2=$C000, 3=$E000
        let n = self.prg.len() / 0x2000;
        if n == 0 {
            return 0;
        }
        let bank = match slot {
            0 => {
                if self.prg_swap {
                    n - 2
                } else {
                    self.regs[6] as usize
                }
            }
            1 => self.regs[7] as usize,
            2 => {
                if self.prg_swap {
                    self.regs[6] as usize
                } else {
                    n - 2
                }
            }
            _ => n - 1,
        };
        let bank = bank % n;
        self.prg[bank * 0x2000 + offset % 0x2000]
    }
    fn chr_bank_addr(&self, addr: u16) -> usize {
        let a = (addr & 0x1FFF) as usize;
        let r = &self.regs;
        if self.chr.len() <= 8192 {
            return a;
        }
        // slot layout depends on the A12 invert bit
        let base = if !self.chr_invert {
            match a {
                0x0000..=0x07FF => (r[0] as usize & !1) * 0x400 + a,
                0x0800..=0x0FFF => (r[1] as usize & !1) * 0x400 + (a - 0x800),
                0x1000..=0x13FF => r[2] as usize * 0x400 + (a - 0x1000),
                0x1400..=0x17FF => r[3] as usize * 0x400 + (a - 0x1400),
                0x1800..=0x1BFF => r[4] as usize * 0x400 + (a - 0x1800),
                0x1C00..=0x1FFF => r[5] as usize * 0x400 + (a - 0x1C00),
                _ => r[0] as usize * 0x400 + a,
            }
        } else {
            match a {
                0x0000..=0x03FF => r[2] as usize * 0x400 + a,
                0x0400..=0x07FF => r[3] as usize * 0x400 + (a - 0x400),
                0x0800..=0x0BFF => r[4] as usize * 0x400 + (a - 0x800),
                0x0C00..=0x0FFF => r[5] as usize * 0x400 + (a - 0xC00),
                0x1000..=0x17FF => (r[0] as usize & !1) * 0x400 + (a - 0x1000),
                _ => (r[1] as usize & !1) * 0x400 + (a - 0x1800),
            }
        };
        base
    }
}

impl Mapper for Mmc3 {
    fn prg_read(&mut self, addr: u16) -> u8 {
        let slot = ((addr - 0x8000) / 0x2000) as usize;
        let off = ((addr - 0x8000) % 0x2000) as usize;
        self.read_prg_slot(slot, off)
    }
    fn prg_write(&mut self, addr: u16, val: u8) {
        // MMC3 register map (each pair is mirrored over its 0x2000 block):
        //   $8000 even: bank select      $8001 odd: bank data
        //   $A000 even: mirroring        $A001 odd: PRG RAM protect
        //   $C000 even: IRQ latch        $C001 odd: IRQ reload + ack
        //   $E000 even: IRQ disable+ack  $E001 odd: IRQ enable
        match addr & 0xE001 {
            0x8000 => {
                self.cmd = val & 0x3F;
                self.chr_invert = val & 0x80 != 0;
                self.prg_swap = val & 0x40 != 0;
            }
            0x8001 => {
                self.regs[(self.cmd & 7) as usize] = val;
            }
            0xA000 => self.mir = if val & 1 == 0 { 1 } else { 0 },
            0xA001 => self.prg_protect = val & 0x80 != 0,
            0xC000 => self.latch = val,
            0xC001 => {
                // reload from the latch on the next clock and acknowledge
                self.counter = 0;
                self.irq_request = false;
            }
            0xE000 => {
                self.enable = false;
                self.irq_request = false;
            }
            0xE001 => self.enable = true,
            _ => {}
        }
    }
    fn chr_read(&mut self, addr: u16) -> u8 {
        let off = self.chr_bank_addr(addr);
        if self.chr.len() == 0 {
            return 0;
        }
        self.chr[off % self.chr.len()]
    }
    fn chr_write(&mut self, addr: u16, val: u8) {
        if self.chr.len() == 8192 {
            self.chr[(addr & 0x1FFF) as usize] = val;
        }
    }
    fn mirroring(&self) -> u8 {
        self.mir
    }
    fn irq_active(&self) -> bool {
        self.irq_request
    }
    fn irq_ack(&mut self) {
        // re-arming happens on the next $C002/$C003 write; here just clear
        self.irq_request = false;
    }
    fn scanline(&mut self, _line: u16) {
        // reload when the counter hits zero, otherwise decrement; an IRQ is
        // raised when the counter reaches zero while enabled
        if self.counter == 0 {
            self.counter = self.latch;
        } else {
            self.counter -= 1;
        }
        if self.counter == 0 && self.enable {
            self.irq_request = true;
        }
    }
    fn sram_enabled(&self) -> bool {
        true
    }
}

// ============================ VRC2 / VRC4 (21, 23) =============================
//
// Mapper 23 groups VRC2b + VRC4f (registers selected by A0/A1) and VRC4e
// (selected by A2/A3). Mapper 21 groups VRC4a (A1/A2) and VRC4c (A6/A7). iNES
// puts several address styles on one mapper, so the register index ORs the
// corresponding address bits; the games only use their own style. PRG is 8K
// banking with the last 8K fixed and the $8000/$C000 slots optionally swapped.
// CHR is 8 x 1K banks. VRC2's $6000 latch uses the console's PRG-RAM window.

#[derive(Clone, Copy, PartialEq)]
enum VrcDecode {
    /// VRC2b/VRC4e/VRC4f (mapper 23): A0|A2 and A1|A3.
    M23,
    /// VRC4a/VRC4c (mapper 21): A1|A6 and A2|A7.
    M21,
}

pub struct Vrc4 {
    prg: Vec<u8>,
    chr: Vec<u8>,
    /// 8 KiB bank at $8000, or at $C000 when `swap` is set.
    prg_bank0: u8,
    /// 8 KiB bank at $A000.
    prg_bank1: u8,
    chr_banks: [u16; 8],
    swap: bool,
    wram_enable: bool,
    /// VRC screen mode: 0 vertical, 1 horizontal, 2/3 one-screen.
    mir: u8,
    irq_latch: u8,
    irq_counter: u8,
    irq_enable: bool,
    irq_after_ack: bool,
    irq_mode_cycle: bool,
    irq_pending: bool,
    prescaler: i16,
    decode: VrcDecode,
}

impl Vrc4 {
    pub fn new(rom: &Rom) -> Self {
        Vrc4 {
            prg: rom.prg.clone(),
            chr: if rom.chr.is_empty() { vec![0u8; 8192] } else { rom.chr.clone() },
            prg_bank0: 0,
            prg_bank1: 0,
            chr_banks: [0; 8],
            swap: false,
            // VRC2b has no WRAM control and keeps its latch always readable,
            // so start enabled; VRC4 games clear this bit when they boot.
            wram_enable: true,
            mir: if rom.info.mirroring_vertical { 0 } else { 1 },
            irq_latch: 0,
            irq_counter: 0,
            irq_enable: false,
            irq_after_ack: false,
            irq_mode_cycle: false,
            irq_pending: false,
            prescaler: 341,
            decode: if rom.info.mapper == 21 { VrcDecode::M21 } else { VrcDecode::M23 },
        }
    }

    fn clock_irq(&mut self) {
        if self.irq_counter == 0xFF {
            self.irq_counter = self.irq_latch;
            self.irq_pending = true;
        } else {
            self.irq_counter = self.irq_counter.wrapping_add(1);
        }
    }
}

impl Mapper for Vrc4 {
    fn prg_read(&mut self, addr: u16) -> u8 {
        let n = (self.prg.len() / 0x2000).max(1);
        let a = (addr - 0x8000) as usize;
        let slot = a / 0x2000;
        let off = a % 0x2000;
        let second_last = n.saturating_sub(2);
        let bank = match slot {
            0 => {
                if self.swap {
                    second_last
                } else {
                    self.prg_bank0 as usize
                }
            }
            1 => self.prg_bank1 as usize,
            2 => {
                if self.swap {
                    self.prg_bank0 as usize
                } else {
                    second_last
                }
            }
            _ => n - 1,
        };
        self.prg[(bank % n) * 0x2000 + off]
    }
    fn prg_write(&mut self, addr: u16, val: u8) {
        if addr < 0x8000 {
            return;
        }
        let group = (addr >> 12) & 0xF;
        let (a0, a1) = match self.decode {
            // VRC2b/VRC4f (A0,A1) + VRC4e (A2,A3)
            VrcDecode::M23 => (
                (addr & 1) | ((addr >> 2) & 1),
                ((addr >> 1) & 1) | ((addr >> 3) & 1),
            ),
            // VRC4a (A1,A2) + VRC4c (A6,A7)
            VrcDecode::M21 => (
                ((addr >> 1) & 1) | ((addr >> 6) & 1),
                ((addr >> 2) & 1) | ((addr >> 7) & 1),
            ),
        };
        let idx = (a1 << 1) | a0;
        match group {
            0x8 => self.prg_bank0 = val & 0x1F,
            0x9 => match idx {
                0 | 1 => self.mir = val & 3,
                2 => {
                    self.swap = val & 0x02 != 0;
                    self.wram_enable = val & 0x01 != 0;
                }
                _ => {}
            },
            0xA => self.prg_bank1 = val & 0x1F,
            0xB..=0xE => {
                let reg = ((group - 0xB) * 2 + (idx >> 1)) as usize;
                let cur = self.chr_banks[reg];
                self.chr_banks[reg] = if idx & 1 == 1 {
                    (cur & 0x00F) | (((val as u16) & 0x1F) << 4)
                } else {
                    (cur & 0x1F0) | ((val as u16) & 0x0F)
                };
            }
            0xF => match idx {
                0 => self.irq_latch = (self.irq_latch & 0xF0) | (val & 0x0F),
                1 => self.irq_latch = (self.irq_latch & 0x0F) | ((val & 0x0F) << 4),
                2 => {
                    self.irq_pending = false;
                    self.prescaler = 341;
                    self.irq_after_ack = val & 0x01 != 0;
                    self.irq_enable = val & 0x02 != 0;
                    self.irq_mode_cycle = val & 0x04 != 0;
                    if self.irq_enable {
                        self.irq_counter = self.irq_latch;
                    }
                }
                _ => {
                    self.irq_pending = false;
                    self.irq_enable = self.irq_after_ack;
                }
            },
            _ => {}
        }
    }
    fn chr_read(&mut self, addr: u16) -> u8 {
        let a = (addr & 0x1FFF) as usize;
        if self.chr.len() <= 8192 {
            return self.chr[a % self.chr.len().max(1)];
        }
        let reg = a / 0x400;
        let off = a % 0x400;
        let n = (self.chr.len() / 0x400).max(1);
        let bank = (self.chr_banks[reg] as usize) % n;
        self.chr[bank * 0x400 + off]
    }
    fn chr_write(&mut self, addr: u16, val: u8) {
        if self.chr.len() <= 8192 {
            let n = self.chr.len().max(1);
            self.chr[(addr & 0x1FFF) as usize % n] = val;
        }
    }
    fn mirroring(&self) -> u8 {
        match self.mir {
            0 => 1, // vertical
            1 => 0, // horizontal
            _ => 2, // one-screen: handled by name_table
        }
    }
    fn name_table(&self, _raw: u8, _x_right: bool) -> Option<u8> {
        match self.mir {
            2 => Some(0),
            3 => Some(1),
            _ => None,
        }
    }
    fn sram_enabled(&self) -> bool {
        self.wram_enable
    }
    fn irq_active(&self) -> bool {
        self.irq_pending
    }
    fn irq_ack(&mut self) {
        self.irq_pending = false;
    }
    fn cpu_cycle(&mut self, cycles: u32) {
        if !self.irq_enable {
            return;
        }
        for _ in 0..cycles {
            if self.irq_mode_cycle {
                self.clock_irq();
            } else {
                self.prescaler -= 3;
                if self.prescaler <= 0 {
                    self.prescaler += 341;
                    self.clock_irq();
                }
            }
        }
    }
}

// ============================ VRC3 (73) =============================

/// VRC3 (Salamander): 16K switchable PRG at $8000 with the last 16K fixed,
/// fixed 8K CHR RAM, and a 16-bit CPU-cycle IRQ counter.
pub struct Vrc3 {
    prg: Vec<u8>,
    chr: Vec<u8>,
    prg_bank: u8,
    mir: u8,
    irq_latch: u16,
    irq_counter: u16,
    irq_enable: bool,
    irq_after_ack: bool,
    irq_mode8: bool,
    irq_pending: bool,
}

impl Vrc3 {
    pub fn new(rom: &Rom) -> Self {
        Vrc3 {
            prg: rom.prg.clone(),
            chr: if rom.chr.is_empty() { vec![0u8; 8192] } else { rom.chr.clone() },
            prg_bank: 0,
            mir: if rom.info.mirroring_vertical { 1 } else { 0 },
            irq_latch: 0,
            irq_counter: 0,
            irq_enable: false,
            irq_after_ack: false,
            irq_mode8: false,
            irq_pending: false,
        }
    }
}

impl Mapper for Vrc3 {
    fn prg_read(&mut self, addr: u16) -> u8 {
        let n = (self.prg.len() / 0x4000).max(1);
        let a = (addr - 0x8000) as usize;
        let bank = if a < 0x4000 {
            (self.prg_bank as usize) % n
        } else {
            n - 1
        };
        self.prg[bank * 0x4000 + (a % 0x4000)]
    }
    fn prg_write(&mut self, addr: u16, val: u8) {
        match addr {
            0x8000..=0x8FFF => self.irq_latch = (self.irq_latch & 0xFFF0) | (val as u16 & 0x0F),
            0x9000..=0x9FFF => {
                self.irq_latch = (self.irq_latch & 0xFF0F) | ((val as u16 & 0x0F) << 4)
            }
            0xA000..=0xAFFF => {
                self.irq_latch = (self.irq_latch & 0xF0FF) | ((val as u16 & 0x0F) << 8)
            }
            0xB000..=0xBFFF => {
                self.irq_latch = (self.irq_latch & 0x0FFF) | ((val as u16 & 0x0F) << 12)
            }
            0xC000..=0xCFFF => {
                self.irq_pending = false;
                self.irq_after_ack = val & 0x01 != 0;
                self.irq_enable = val & 0x02 != 0;
                self.irq_mode8 = val & 0x04 != 0;
                if self.irq_enable {
                    // control writes always reload all 16 bits
                    self.irq_counter = self.irq_latch;
                }
            }
            0xD000..=0xDFFF => {
                self.irq_pending = false;
                self.irq_enable = self.irq_after_ack;
            }
            0xF000..=0xFFFF => self.prg_bank = val & 0x07,
            _ => {}
        }
    }
    fn chr_read(&mut self, addr: u16) -> u8 {
        self.chr[(addr & 0x1FFF) as usize % self.chr.len().max(1)]
    }
    fn chr_write(&mut self, addr: u16, val: u8) {
        if self.chr.len() <= 8192 {
            let n = self.chr.len().max(1);
            self.chr[(addr & 0x1FFF) as usize % n] = val;
        }
    }
    fn mirroring(&self) -> u8 {
        self.mir
    }
    fn irq_active(&self) -> bool {
        self.irq_pending
    }
    fn irq_ack(&mut self) {
        self.irq_pending = false;
    }
    fn cpu_cycle(&mut self, cycles: u32) {
        if !self.irq_enable {
            return;
        }
        for _ in 0..cycles {
            if self.irq_mode8 {
                let lo = (self.irq_counter as u8).wrapping_add(1);
                if lo == 0 {
                    let keep = self.irq_counter & 0xFF00;
                    self.irq_counter = keep | (self.irq_latch & 0x00FF);
                    self.irq_pending = true;
                } else {
                    self.irq_counter = (self.irq_counter & 0xFF00) | lo as u16;
                }
            } else {
                let (next, overflow) = self.irq_counter.overflowing_add(1);
                if overflow {
                    self.irq_counter = self.irq_latch;
                    self.irq_pending = true;
                } else {
                    self.irq_counter = next;
                }
            }
        }
    }
}

// ============================ J87 (87) =============================

/// J87: fixed 16K/32K PRG and an 8K CHR ROM bank selected through the
/// $6000-$7FFF window (bits 0 and 1).
pub struct J87 {
    prg: Vec<u8>,
    chr: Vec<u8>,
    chr_bank: u8,
    mir: u8,
}

impl J87 {
    pub fn new(rom: &Rom) -> Self {
        J87 {
            prg: rom.prg.clone(),
            chr: if rom.chr.is_empty() { vec![0u8; 8192] } else { rom.chr.clone() },
            chr_bank: 0,
            mir: if rom.info.mirroring_vertical { 1 } else { 0 },
        }
    }
}

impl Mapper for J87 {
    fn prg_read(&mut self, addr: u16) -> u8 {
        let a = (addr - 0x8000) as usize;
        self.prg[a % self.prg.len().max(1)]
    }
    fn prg_write(&mut self, _addr: u16, _val: u8) {}
    fn prg_ram_write(&mut self, addr: u16, val: u8) -> bool {
        if (0x6000..=0x7FFF).contains(&addr) {
            self.chr_bank = val & 0x03;
            return true;
        }
        false
    }
    fn chr_read(&mut self, addr: u16) -> u8 {
        let a = (addr & 0x1FFF) as usize;
        if self.chr.len() <= 8192 {
            return self.chr[a % self.chr.len().max(1)];
        }
        let n = (self.chr.len() / 0x2000).max(1);
        let bank = (self.chr_bank as usize) % n;
        self.chr[(bank * 0x2000 + a) % self.chr.len()]
    }
    fn chr_write(&mut self, addr: u16, val: u8) {
        if self.chr.len() <= 8192 {
            let n = self.chr.len().max(1);
            self.chr[(addr & 0x1FFF) as usize % n] = val;
        }
    }
    fn mirroring(&self) -> u8 {
        self.mir
    }
    fn sram_enabled(&self) -> bool {
        false
    }
}

// ============================ RAMBO-1 (64) =============================

/// Tengen RAMBO-1: MMC3-like 8K PRG banking with three switchable slots and
/// an 8K fixed last slot, 1K/2K CHR modes, and an IRQ counter that supports
/// scanline and CPU-cycle modes.
pub struct Rambo1 {
    prg: Vec<u8>,
    chr: Vec<u8>,
    regs: [u8; 16],
    cmd: u8,
    /// 0 horizontal, 1 vertical.
    mir: u8,
    irq_latch: u8,
    irq_counter: u8,
    irq_enable: bool,
    irq_pending: bool,
    irq_mode_cycle: bool,
    irq_reload: bool,
    cycle_acc: u32,
}

impl Rambo1 {
    pub fn new(rom: &Rom) -> Self {
        Rambo1 {
            prg: rom.prg.clone(),
            chr: if rom.chr.is_empty() { vec![0u8; 8192] } else { rom.chr.clone() },
            regs: [0; 16],
            cmd: 0,
            mir: if rom.info.mirroring_vertical { 1 } else { 0 },
            irq_latch: 0,
            irq_counter: 0,
            irq_enable: false,
            irq_pending: false,
            irq_mode_cycle: false,
            irq_reload: false,
            cycle_acc: 0,
        }
    }

    fn clock_irq(&mut self) {
        if self.irq_reload {
            self.irq_counter = self.irq_latch;
            if self.irq_latch != 0 {
                self.irq_counter |= 1;
            }
            self.irq_reload = false;
        } else if self.irq_counter == 0 {
            self.irq_counter = self.irq_latch;
        } else {
            self.irq_counter -= 1;
        }
        if self.irq_counter == 0 && self.irq_enable {
            self.irq_pending = true;
        }
    }
}

impl Mapper for Rambo1 {
    fn prg_read(&mut self, addr: u16) -> u8 {
        let n = (self.prg.len() / 0x2000).max(1);
        let a = (addr - 0x8000) as usize;
        let slot = a / 0x2000;
        let off = a % 0x2000;
        let mode = self.cmd & 0x40 != 0;
        let r6 = self.regs[6] as usize;
        let r7 = self.regs[7] as usize;
        let rf = self.regs[15] as usize;
        let bank = match slot {
            0 => {
                if mode {
                    rf
                } else {
                    r6
                }
            }
            1 => r7,
            2 => {
                if mode {
                    r6
                } else {
                    rf
                }
            }
            _ => n - 1,
        };
        self.prg[(bank % n) * 0x2000 + off]
    }
    fn prg_write(&mut self, addr: u16, val: u8) {
        match (addr >> 12) & 0xF {
            0x8 | 0x9 => {
                if addr & 1 == 0 {
                    self.cmd = val;
                } else {
                    self.regs[(self.cmd & 0x0F) as usize] = val;
                }
            }
            0xA | 0xB => {
                if addr & 1 == 0 {
                    self.mir = val & 1;
                }
            }
            0xC | 0xD => {
                if addr & 1 == 0 {
                    self.irq_latch = val;
                } else {
                    self.irq_mode_cycle = val & 1 != 0;
                    self.irq_counter = 0;
                    self.irq_reload = true;
                    self.cycle_acc = 0;
                }
            }
            0xE | 0xF => {
                if addr & 1 == 0 {
                    self.irq_enable = false;
                    self.irq_pending = false;
                } else {
                    self.irq_enable = true;
                }
            }
            _ => {}
        }
    }
    fn chr_read(&mut self, addr: u16) -> u8 {
        let a = (addr & 0x1FFF) as usize;
        if self.chr.len() <= 8192 {
            return self.chr[a % self.chr.len().max(1)];
        }
        let slot = a / 0x400;
        let off = a % 0x400;
        let k = self.cmd & 0x20 != 0; // full 1K CHR mode
        let inv = self.cmd & 0x80 != 0; // CHR A12 inversion
        let r = |i: usize| self.regs[i] as usize;
        let bank = if !inv {
            match slot {
                0 => r(0),
                1 => {
                    if k {
                        r(8)
                    } else {
                        r(0) | 1
                    }
                }
                2 => r(1),
                3 => {
                    if k {
                        r(9)
                    } else {
                        r(1) | 1
                    }
                }
                4 => r(2),
                5 => r(3),
                6 => r(4),
                _ => r(5),
            }
        } else {
            match slot {
                0 => r(2),
                1 => r(3),
                2 => r(4),
                3 => r(5),
                4 => r(0),
                5 => {
                    if k {
                        r(8)
                    } else {
                        r(0) | 1
                    }
                }
                6 => r(1),
                _ => {
                    if k {
                        r(9)
                    } else {
                        r(1) | 1
                    }
                }
            }
        };
        let n = (self.chr.len() / 0x400).max(1);
        self.chr[(bank % n) * 0x400 + off]
    }
    fn chr_write(&mut self, addr: u16, val: u8) {
        if self.chr.len() <= 8192 {
            let n = self.chr.len().max(1);
            self.chr[(addr & 0x1FFF) as usize % n] = val;
        }
    }
    fn mirroring(&self) -> u8 {
        self.mir
    }
    fn sram_enabled(&self) -> bool {
        false
    }
    fn irq_active(&self) -> bool {
        self.irq_pending
    }
    fn irq_ack(&mut self) {
        self.irq_pending = false;
    }
    fn scanline(&mut self, _line: u16) {
        if !self.irq_mode_cycle {
            self.clock_irq();
        }
    }
    fn cpu_cycle(&mut self, cycles: u32) {
        if !self.irq_mode_cycle {
            return;
        }
        self.cycle_acc += cycles;
        let clocks = self.cycle_acc / 4;
        self.cycle_acc %= 4;
        for _ in 0..clocks {
            self.clock_irq();
        }
    }
}

// ============================ Sunsoft-3 (67) =============================

/// Sunsoft-3: 16K switchable PRG at $8000 with the last bank fixed, four 2K
/// CHR slots, and a down-counting CPU-cycle IRQ.
pub struct Sunsoft3 {
    prg: Vec<u8>,
    chr: Vec<u8>,
    prg_bank: u8,
    chr_banks: [u8; 4],
    /// 0 vertical, 1 horizontal, 2/3 one-screen.
    mir: u8,
    irq_counter: u16,
    irq_counting: bool,
    irq_high_toggle: bool,
    irq_pending: bool,
}

impl Sunsoft3 {
    pub fn new(rom: &Rom) -> Self {
        Sunsoft3 {
            prg: rom.prg.clone(),
            chr: if rom.chr.is_empty() { vec![0u8; 8192] } else { rom.chr.clone() },
            prg_bank: 0,
            chr_banks: [0; 4],
            // mapper 67 uses 0=vertical, 1=horizontal
            mir: if rom.info.mirroring_vertical { 0 } else { 1 },
            irq_counter: 0,
            irq_counting: false,
            irq_high_toggle: false,
            irq_pending: false,
        }
    }
}

impl Mapper for Sunsoft3 {
    fn prg_read(&mut self, addr: u16) -> u8 {
        let n = (self.prg.len() / 0x4000).max(1);
        let a = (addr - 0x8000) as usize;
        let bank = if a < 0x4000 {
            (self.prg_bank as usize) % n
        } else {
            n - 1
        };
        self.prg[bank * 0x4000 + (a % 0x4000)]
    }
    fn prg_write(&mut self, addr: u16, val: u8) {
        match addr & 0xF800 {
            0x8000 => self.irq_pending = false, // acknowledge
            0x8800 => self.chr_banks[0] = val,
            0x9800 => self.chr_banks[1] = val,
            0xA800 => self.chr_banks[2] = val,
            0xB800 => self.chr_banks[3] = val,
            0xC800 => {
                if !self.irq_high_toggle {
                    // first write: high byte
                    self.irq_counter = (self.irq_counter & 0x00FF) | ((val as u16) << 8);
                    self.irq_high_toggle = true;
                } else {
                    // second write: low byte
                    self.irq_counter = (self.irq_counter & 0xFF00) | val as u16;
                    self.irq_high_toggle = false;
                }
            }
            0xD800 => {
                self.irq_counting = val & 0x10 != 0;
                self.irq_high_toggle = false;
            }
            0xE800 => self.mir = val & 3,
            0xF800 => self.prg_bank = val & 0x0F,
            _ => {}
        }
    }
    fn chr_read(&mut self, addr: u16) -> u8 {
        let a = (addr & 0x1FFF) as usize;
        let n = (self.chr.len() / 0x800).max(1);
        let bank = (self.chr_banks[a / 0x800] as usize) % n;
        self.chr[bank * 0x800 + (a % 0x800)]
    }
    fn chr_write(&mut self, addr: u16, val: u8) {
        if self.chr.len() <= 8192 {
            let n = self.chr.len().max(1);
            self.chr[(addr & 0x1FFF) as usize % n] = val;
        }
    }
    fn mirroring(&self) -> u8 {
        match self.mir {
            0 => 1, // vertical
            1 => 0, // horizontal
            _ => 2, // one-screen
        }
    }
    fn name_table(&self, _raw: u8, _x_right: bool) -> Option<u8> {
        match self.mir {
            2 => Some(0),
            3 => Some(1),
            _ => None,
        }
    }
    fn irq_active(&self) -> bool {
        self.irq_pending
    }
    fn irq_ack(&mut self) {
        self.irq_pending = false;
    }
    fn cpu_cycle(&mut self, cycles: u32) {
        if !self.irq_counting {
            return;
        }
        for _ in 0..cycles {
            if self.irq_counter == 0 {
                self.irq_counter = 0xFFFF;
                self.irq_pending = true;
                self.irq_counting = false;
                break;
            }
            self.irq_counter -= 1;
        }
    }
}

// ============================ Sunsoft FME-7 (69) =============================

/// Sunsoft FME-7 / 5A / 5B: command+parameter register pair, 8K PRG and 1K
/// CHR banking, switchable mirroring, and a 16-bit down-counting cycle IRQ.
pub struct Fme7 {
    prg: Vec<u8>,
    chr: Vec<u8>,
    cmd: u8,
    /// Registers $8-$B: $6000 window, $8000, $A000, $C000.
    prg_banks: [u8; 4],
    chr_banks: [u8; 8],
    /// 0 horizontal, 1 vertical, 2/3 one-screen.
    mir: u8,
    irq_control: u8,
    irq_counter: u16,
    irq_pending: bool,
}

impl Fme7 {
    pub fn new(rom: &Rom) -> Self {
        Fme7 {
            prg: rom.prg.clone(),
            chr: if rom.chr.is_empty() { vec![0u8; 8192] } else { rom.chr.clone() },
            cmd: 0,
            prg_banks: [0; 4],
            chr_banks: [0; 8],
            mir: if rom.info.mirroring_vertical { 1 } else { 0 },
            irq_control: 0,
            irq_counter: 0,
            irq_pending: false,
        }
    }
}

impl Mapper for Fme7 {
    fn prg_read(&mut self, addr: u16) -> u8 {
        let n = (self.prg.len() / 0x2000).max(1);
        let a = (addr - 0x8000) as usize;
        let bank = match a / 0x2000 {
            0 => self.prg_banks[1] as usize,
            1 => self.prg_banks[2] as usize,
            2 => self.prg_banks[3] as usize,
            _ => n - 1,
        };
        self.prg[(bank % n) * 0x2000 + (a % 0x2000)]
    }
    fn prg_write(&mut self, addr: u16, val: u8) {
        match addr & 0xE000 {
            0x8000 => self.cmd = val & 0x0F,
            0xA000 => match self.cmd {
                0x0..=0x7 => self.chr_banks[self.cmd as usize] = val,
                0x8 => self.prg_banks[0] = val,
                0x9 => self.prg_banks[1] = val,
                0xA => self.prg_banks[2] = val,
                0xB => self.prg_banks[3] = val,
                0xC => self.mir = val & 3,
                0xD => {
                    self.irq_control = val;
                    self.irq_pending = false; // any write acks
                }
                0xE => self.irq_counter = (self.irq_counter & 0xFF00) | val as u16,
                0xF => self.irq_counter = (self.irq_counter & 0x00FF) | ((val as u16) << 8),
                _ => {}
            },
            _ => {}
        }
    }
    fn chr_read(&mut self, addr: u16) -> u8 {
        let a = (addr & 0x1FFF) as usize;
        if self.chr.len() <= 8192 {
            return self.chr[a % self.chr.len().max(1)];
        }
        let n = (self.chr.len() / 0x400).max(1);
        let bank = (self.chr_banks[a / 0x400] as usize) % n;
        self.chr[bank * 0x400 + (a % 0x400)]
    }
    fn chr_write(&mut self, addr: u16, val: u8) {
        if self.chr.len() <= 8192 {
            let n = self.chr.len().max(1);
            self.chr[(addr & 0x1FFF) as usize % n] = val;
        }
    }
    fn mirroring(&self) -> u8 {
        match self.mir {
            0 => 0, // horizontal
            1 => 1, // vertical
            _ => 2, // one-screen
        }
    }
    fn name_table(&self, _raw: u8, _x_right: bool) -> Option<u8> {
        match self.mir {
            2 => Some(0),
            3 => Some(1),
            _ => None,
        }
    }
    fn sram_enabled(&self) -> bool {
        self.prg_banks[0] & 0x80 != 0
    }
    fn prg_ram_read(&mut self, addr: u16) -> Option<u8> {
        // When the $6000 slot is mapped to ROM, expose that PRG bank.
        if self.prg_banks[0] & 0x40 == 0 {
            let n = (self.prg.len() / 0x2000).max(1);
            let bank = (self.prg_banks[0] as usize & 0x3F) % n;
            Some(self.prg[bank * 0x2000 + (addr - 0x6000) as usize])
        } else {
            None
        }
    }
    fn irq_active(&self) -> bool {
        self.irq_pending
    }
    fn irq_ack(&mut self) {
        self.irq_pending = false;
    }
    fn cpu_cycle(&mut self, cycles: u32) {
        if self.irq_control & 0x80 == 0 {
            return;
        }
        for _ in 0..cycles {
            if self.irq_counter == 0 {
                self.irq_counter = 0xFFFF;
                if self.irq_control & 0x01 != 0 {
                    self.irq_pending = true;
                }
            } else {
                self.irq_counter -= 1;
            }
        }
    }
}

// ============================ AxROM (7) =============================

pub struct Axrom {
    prg: Vec<u8>,
    chr: Vec<u8>,
    reg: u8,
}

impl Axrom {
    pub fn new(rom: &Rom) -> Self {
        Axrom {
            prg: rom.prg.clone(),
            chr: if rom.chr.is_empty() { vec![0u8; 8192] } else { rom.chr.clone() },
            reg: 0,
        }
    }
}

impl Mapper for Axrom {
    fn prg_read(&mut self, addr: u16) -> u8 {
        // AxROM maps one switchable 32K bank at $8000-$FFFF
        if self.prg.len() < 0x8000 {
            return 0;
        }
        let banks = self.prg.len() / 0x8000;
        let bank = (self.reg & 0x07) as usize % banks;
        self.prg[bank * 0x8000 + (addr - 0x8000) as usize]
    }
    fn prg_write(&mut self, addr: u16, val: u8) {
        if addr >= 0x8000 {
            self.reg = val;
        }
    }
    fn chr_read(&mut self, addr: u16) -> u8 {
        self.chr[(addr & 0x1FFF) as usize % self.chr.len().max(1)]
    }
    fn chr_write(&mut self, addr: u16, val: u8) {
        if self.chr.len() == 8192 {
            self.chr[(addr & 0x1FFF) as usize] = val;
        }
    }
    fn mirroring(&self) -> u8 {
        2 // single screen, selected in name_table
    }
    fn name_table(&self, _raw: u8, _x_right: bool) -> Option<u8> {
        Some(if self.reg & 0x10 != 0 { 1 } else { 0 })
    }
}

// ============================ MMC2 (9, approx) =============================

pub struct Mmc2 {
    prg: Vec<u8>,
    chr: Vec<u8>,
    reg0: u8, // 8K at $A000
    reg1: u8, // 8K at $C000
    l1a: u8,  // selected after $3F08 read
    l1b: u8,  // after $3F18
    l2a: u8,  // after $3F10
    l2b: u8,  // after $3F1B
    sel1: bool, // current first 4K latch: false=l1a
    sel2: bool,
    mode: u8,
    mir: u8,
}

impl Mmc2 {
    pub fn new(rom: &Rom) -> Self {
        Mmc2 {
            prg: rom.prg.clone(),
            chr: rom.chr.clone(),
            reg0: 0,
            reg1: 0,
            l1a: 0,
            l1b: 0,
            l2a: 0,
            l2b: 0,
            sel1: false,
            sel2: false,
            mode: 0,
            mir: 0,
        }
    }
}

impl Mapper for Mmc2 {
    fn prg_read(&mut self, addr: u16) -> u8 {
        let a = (addr - 0x8000) as usize;
        let n = self.prg.len() / 0x2000;
        if n == 0 {
            return 0;
        }
        let bank = match a / 0x2000 {
            0 => 0, // fixed first 16K
            1 => 2 * (self.reg0 as usize % n),
            2 => 2 * (self.reg0 as usize % n) + 1,
            3 => 2 * (self.reg1 as usize % n),
            4 => 2 * (self.reg1 as usize % n) + 1,
            _ => n - 1,
        };
        self.prg[(bank * 0x2000 + a % 0x2000) % self.prg.len()]
    }
    fn prg_write(&mut self, addr: u16, val: u8) {
        match addr {
            0x8000..=0x9FFF => self.reg0 = val,
            0xA000..=0xBFFF => self.reg1 = val,
            0xC000..=0xC7FF => self.l1a = val,
            0xC800..=0xCFFF => self.l1b = val,
            0xD000..=0xD7FF => self.l2a = val,
            0xD800..=0xDFFF => self.l2b = val,
            0xE000..=0xE7FF => self.mode = val,
            0xE800..=0xFFFF => self.mir = val,
            _ => {}
        }
    }
    fn chr_read(&mut self, addr: u16) -> u8 {
        let a = (addr & 0x1FFF) as usize;
        let bank: usize = if a < 0x1000 {
            if self.mode & 1 != 0 {
                if self.sel2 {
                    self.l2b as usize
                } else {
                    self.l2a as usize
                }
            } else if self.sel1 {
                self.l1b as usize
            } else {
                self.l1a as usize
            }
        } else {
            if self.mode & 1 != 0 {
                if self.sel1 {
                    self.l1b as usize
                } else {
                    self.l1a as usize
                }
            } else if self.sel2 {
                self.l2b as usize
            } else {
                self.l2a as usize
            }
        };
        if self.chr.len() < 0x1000 {
            return self.chr.get(a % self.chr.len().max(1)).copied().unwrap_or(0);
        }
        self.chr[(bank * 0x1000 + a % 0x1000) % self.chr.len()]
    }
    fn chr_write(&mut self, _a: u16, _v: u8) {}
    fn mirroring(&self) -> u8 {
        match self.mir & 3 {
            0 => 1,
            1 => 0,
            2 => 2, // one-screen lower: handled by name_table? approximate vertical
            _ => 2,
        }
    }
    fn name_table(&self, _raw: u8, _x_right: bool) -> Option<u8> {
        match self.mir & 3 {
            2 => Some(0), // one-screen lower
            3 => Some(1), // one-screen upper
            _ => None,
        }
    }
    fn palette_access(&mut self, addr: u16, read: bool) {
        if !read {
            return;
        }
        match addr & 0x1F {
            0x08 => self.sel1 = false,
            0x18 => self.sel1 = true,
            0x10 => self.sel2 = false,
            0x1B => self.sel2 = true,
            _ => {}
        }
    }
}

// ============================ Color Dreams (11) =============================

pub struct ColorDreams {
    prg: Vec<u8>,
    chr: Vec<u8>,
    prg_bank: u8,
    chr_bank: u8,
}

impl ColorDreams {
    pub fn new(rom: &Rom) -> Self {
        ColorDreams {
            prg: rom.prg.clone(),
            chr: if rom.chr.is_empty() { vec![0u8; 8192] } else { rom.chr.clone() },
            prg_bank: 0,
            chr_bank: 0,
        }
    }
}

impl Mapper for ColorDreams {
    fn prg_read(&mut self, addr: u16) -> u8 {
        let a = (addr - 0x8000) as usize;
        if self.prg.len() <= 0x8000 {
            return self.prg[a % self.prg.len()];
        }
        let n = self.prg.len() / 0x4000;
        let bank = self.prg_bank as usize % n;
        self.prg[bank * 0x4000 + a % 0x4000]
    }
    fn prg_write(&mut self, addr: u16, val: u8) {
        if addr >= 0x8000 {
            self.prg_bank = val & 0x03;
            self.chr_bank = (val >> 4) & 0x03;
        }
    }
    fn chr_read(&mut self, addr: u16) -> u8 {
        let a = (addr & 0x1FFF) as usize;
        if self.chr.len() == 8192 {
            self.chr[a]
        } else {
            let n = self.chr.len() / 0x2000;
            self.chr[(self.chr_bank as usize % n) * 0x2000 + a]
        }
    }
    fn chr_write(&mut self, addr: u16, val: u8) {
        if self.chr.len() == 8192 {
            self.chr[(addr & 0x1FFF) as usize] = val;
        }
    }
    fn mirroring(&self) -> u8 {
        0
    }
}

// ============================ MN3065 (66) =============================

pub struct Mn3065 {
    prg: Vec<u8>,
    chr: Vec<u8>,
    prg_bank: u8,
    chr_bank: u8,
    mir: u8,
}

impl Mn3065 {
    pub fn new(rom: &Rom) -> Self {
        Mn3065 {
            prg: rom.prg.clone(),
            chr: if rom.chr.is_empty() { vec![0u8; 8192] } else { rom.chr.clone() },
            prg_bank: 0,
            chr_bank: 0,
            mir: if rom.info.mirroring_vertical { 1 } else { 0 },
        }
    }
}

impl Mapper for Mn3065 {
    fn prg_read(&mut self, addr: u16) -> u8 {
        let a = (addr - 0x8000) as usize;
        let banks = (self.prg.len() / 0x8000).max(1);
        let bank = (self.prg_bank as usize) % banks;
        self.prg[bank * 0x8000 + a]
    }
    fn prg_write(&mut self, addr: u16, val: u8) {
        if addr >= 0x8000 {
            // GNROM/MHROM: bits 0-1 CHR bank, bits 4-5 PRG (32K) bank
            self.chr_bank = val & 0x03;
            self.prg_bank = (val >> 4) & 0x03;
        }
    }
    fn chr_read(&mut self, addr: u16) -> u8 {
        let a = (addr & 0x1FFF) as usize;
        if self.chr.len() == 8192 {
            self.chr[a]
        } else {
            let n = (self.chr.len() / 0x2000).max(1);
            self.chr[(self.chr_bank as usize % n) * 0x2000 + a]
        }
    }
    fn chr_write(&mut self, addr: u16, val: u8) {
        if self.chr.len() == 8192 {
            self.chr[(addr & 0x1FFF) as usize] = val;
        }
    }
    fn mirroring(&self) -> u8 {
        self.mir
    }
}

// ============================ factory =============================

pub fn create(rom: &Rom) -> Result<Box<dyn Mapper>, String> {
    let m = match rom.info.mapper {
        0 => Box::new(Nrom::new(rom)) as Box<dyn Mapper>,
        1 => Box::new(Mmc1::new(rom)),
        2 => Box::new(Uxrom::new(rom)),
        3 => Box::new(Cnrom::new(rom)),
        4 | 121 => Box::new(Mmc3::new(rom)),
        7 => Box::new(Axrom::new(rom)),
        9 => Box::new(Mmc2::new(rom)),
        11 => Box::new(ColorDreams::new(rom)),
        21 => Box::new(Vrc4::new(rom)),
        23 => Box::new(Vrc4::new(rom)),
        64 => Box::new(Rambo1::new(rom)),
        66 => Box::new(Mn3065::new(rom)),
        67 => Box::new(Sunsoft3::new(rom)),
        69 => Box::new(Fme7::new(rom)),
        73 => Box::new(Vrc3::new(rom)),
        87 => Box::new(J87::new(rom)),
        other => {
            return Err(format!(
                "暂不支持 Mapper {}（本模拟器支持 0/1/2/3/4/7/9/11/21/23/64/66/67/69/73/87）",
                other
            ))
        }
    };
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rom::{Rom, RomInfo};

    fn synth_rom(mapper: u16, prg_banks16k: usize, chr_banks8k: usize) -> Rom {
        Rom {
            info: RomInfo {
                mapper,
                submapper: 0,
                prg_banks_16k: prg_banks16k,
                chr_banks_8k: chr_banks8k,
                mirroring_vertical: false,
                battery: false,
                trainer: false,
                four_screen: false,
                prg_ram_size: 0,
                is_nes20: false,
                title: String::new(),
            },
            prg: (0..prg_banks16k).flat_map(|b| vec![b as u8; 16384]).collect(),
            chr: if chr_banks8k == 0 {
                Vec::new()
            } else {
                (0..chr_banks8k).flat_map(|b| vec![64 + b as u8; 8192]).collect()
            },
            trainer_data: None,
        }
    }

    #[test]
    fn mmc1_serial_bank_switch() {
        let rom = synth_rom(1, 4, 0);
        let mut m = Mmc1::new(&rom);
        // ctrl = 0b00011: PRG mode 0 (32K switch), mirroring bits=3 (horizontal)
        let ctrl = 0x03u8;
        for i in 0..5 {
            m.prg_write(0x8000, ((ctrl >> i) & 1) as u8); // $8000 block = control
        }
        assert_eq!(m.mirroring(), 0);
        // now load prg bank: mode 0 uses even 16K pairs; $E000 block = PRG
        for i in 0..5 {
            m.prg_write(0xE000, (2 >> i) & 1);
        }
        // after 5th bit, register loads: bank 2 -> $8000 should read prg[2*16K]
        assert_eq!(m.prg_read(0x8000), 2);
        assert_eq!(m.prg_read(0xC000), 3);
    }

    #[test]
    fn mmc3_banks_and_irq() {
        let rom = synth_rom(4, 8, 4); // 128K prg (8x16K), 32K chr
        let mut m = Mmc3::new(&rom);
        // $8000-$9FFF <- reg6 (8K units), $A000-$BFFF <- reg7, $C000 = second-to-last 8K, $E000 = last
        m.prg_write(0x8000, 6); // command = reg6
        m.prg_write(0x8001, 4); // 8K bank 4 -> byte offset 0x8000 -> 16K bank 2 (value 2)
        assert_eq!(m.prg_read(0x8000), 2);
        m.prg_write(0x8000, 7); // command = reg7
        m.prg_write(0x8001, 5); // 8K bank 5 -> second half of 16K bank 2
        assert_eq!(m.prg_read(0xA000), 2);
        // fixed slots: $C000 = 8K unit 14, $E000 = unit 15 (both in 16K bank 7)
        assert_eq!(m.prg_read(0xC000), 7);
        assert_eq!(m.prg_read(0xE000), 7);
        // IRQ: latch 2, enable via $E001, reload via $C001
        m.prg_write(0xC000, 2);
        m.prg_write(0xE001, 0);
        m.prg_write(0xC001, 0);
        assert!(!m.irq_active());
        m.scanline(1); // loads the latch (2)
        assert!(!m.irq_active());
        m.scanline(2); // 2 -> 1
        assert!(!m.irq_active());
        m.scanline(3); // 1 -> 0, IRQ
        assert!(m.irq_active());
        m.prg_write(0xE000, 0); // acknowledge
        assert!(!m.irq_active());
    }

    #[test]
    fn mmc3_chr_slots() {
        let mut rom = synth_rom(4, 2, 4); // 32K CHR = 32 x 1K units
        for i in 0..rom.chr.len() {
            rom.chr[i] = (i / 0x400) as u8;
        }
        let mut m = Mmc3::new(&rom);
        // cmd0: 2K-granular (low bit forced 0) at $0000-$07FF
        m.prg_write(0x8000, 0);
        m.prg_write(0x8001, 2);
        assert_eq!(m.chr_read(0x0000), 2);
        assert_eq!(m.chr_read(0x07FF), 3);
        // cmd1: 2K-granular at $0800-$0FFF
        m.prg_write(0x8000, 1);
        m.prg_write(0x8001, 5); // -> unit 4
        assert_eq!(m.chr_read(0x0800), 4);
        assert_eq!(m.chr_read(0x0FFF), 5);
        // cmd2: 1K at $1000-$13FF
        m.prg_write(0x8000, 2);
        m.prg_write(0x8001, 7);
        assert_eq!(m.chr_read(0x1000), 7);
    }

    #[test]
    fn mmc1_mode3_switches_low_slot() {
        let rom = synth_rom(1, 4, 0); // 64K PRG = 4 x 16K banks
        let mut m = Mmc1::new(&rom);
        // control: PRG mode 3 (bits 2-3 = 11), mirroring vertical (2)
        let ctrl = 0b0000_1110u8;
        for i in 0..5 {
            m.prg_write(0x8000, (ctrl >> i) & 1);
        }
        for i in 0..5 {
            m.prg_write(0xE000, (1 >> i) & 1); // bank 1
        }
        assert_eq!(m.prg_read(0x8000), 1); // low slot switches
        assert_eq!(m.prg_read(0xC000), 3); // last bank is fixed
    }

    #[test]
    fn mmc1_modes_zero_and_one_switch_32k() {
        let rom = synth_rom(1, 4, 0); // 64K PRG = 4 x 16K banks
        let mut m = Mmc1::new(&rom);
        for mode in [0u8, 1u8] {
            let ctrl = (mode << 2) | 0b11; // PRG mode + horizontal mirroring
            for i in 0..5 {
                m.prg_write(0x8000, (ctrl >> i) & 1);
            }
            for i in 0..5 {
                m.prg_write(0xE000, (2 >> i) & 1); // bank 2 -> even 32K bank
            }
            assert_eq!(m.prg_read(0x8000), 2, "mode {}", mode);
            assert_eq!(m.prg_read(0xC000), 3, "mode {}", mode);
        }
    }

    #[test]
    fn mmc1_prg_ram_stays_enabled() {
        let rom = synth_rom(1, 4, 0);
        let mut m = Mmc1::new(&rom);
        assert!(m.sram_enabled());
        // switching PRG mode must not disable the cartridge RAM
        for ctrl in [0b0000_0000u8, 0b0000_1100, 0b0001_1111] {
            for i in 0..5 {
                m.prg_write(0x8000, (ctrl >> i) & 1);
            }
            assert!(m.sram_enabled());
        }
    }

    #[test]
    fn mmc1_one_screen_name_table_is_explicit() {
        let rom = synth_rom(1, 4, 0);
        let mut m = Mmc1::new(&rom);
        let mut write_ctrl = |m: &mut Mmc1, v: u8| {
            for i in 0..5 {
                m.prg_write(0x8000, (v >> i) & 1);
            }
        };
        write_ctrl(&mut m, 0b0000_0000); // one-screen lower
        assert_eq!(m.name_table(3, false), Some(0));
        write_ctrl(&mut m, 0b0000_0001); // one-screen upper
        assert_eq!(m.name_table(0, false), Some(1));
        write_ctrl(&mut m, 0b0000_0010); // vertical: no override
        assert_eq!(m.name_table(0, false), None);
    }

    #[test]
    fn mmc3_register_decode() {
        let rom = synth_rom(4, 8, 0);
        let mut m = Mmc3::new(&rom);
        // $A000 is mirroring, not PRG RAM protect
        assert_eq!(m.mirroring(), 0); // header says horizontal
        m.prg_write(0xA000, 0);
        assert_eq!(m.mirroring(), 1);
        m.prg_write(0xA000, 1);
        assert_eq!(m.mirroring(), 0);
        // $E000 disables/acks IRQ and must not touch the bank registers
        m.prg_write(0x8000, 6);
        m.prg_write(0x8001, 4);
        m.prg_write(0xC000, 1);
        m.prg_write(0xE001, 0); // enable
        m.scanline(0);
        m.scanline(0);
        assert!(m.irq_active());
        m.prg_write(0xE000, 0); // disable + ack
        assert!(!m.irq_active());
        assert_eq!(m.prg_read(0x8000), 2); // bank config untouched
    }

    #[test]
    fn mmc3_mirroring_via_ppu_raw() {
        let rom = synth_rom(4, 2, 0);
        let mut m = Mmc3::new(&rom);
        assert_eq!(m.mirroring(), 0);
        m.prg_write(0xA000, 0);
        assert_eq!(m.mirroring(), 1);
    }

    #[test]
    fn axrom_32k_banks_and_single_screen() {
        let rom = synth_rom(7, 8, 0); // 128K = 4 x 32K banks
        let mut m = Axrom::new(&rom);
        m.prg_write(0x8000, 2); // 32K bank 2 -> 16K bank 4
        assert_eq!(m.prg_read(0x8000), 4);
        m.prg_write(0x8000, 0x10 | 1); // bank 1 + one-screen upper
        assert_eq!(m.prg_read(0x8000), 2);
        assert_eq!(m.name_table(0, false), Some(1));
        m.prg_write(0x8000, 0x01); // bit4 clear -> one-screen lower
        assert_eq!(m.name_table(0, false), Some(0));
    }

    #[test]
    fn mapper66_32k_prg_and_8k_chr_banks() {
        let rom = synth_rom(66, 4, 4); // 64K PRG (2 x 32K), 32K CHR (4 x 8K)
        let mut m = Mn3065::new(&rom);
        m.prg_write(0x8000, 0x10 | 0x02); // PRG bank 1, CHR bank 2
        assert_eq!(m.prg_read(0x8000), 2); // 32K bank 1 -> 16K bank 2
        assert_eq!(m.prg_read(0xC000), 3);
        assert_eq!(m.chr_read(0x0000), 64 + 2);
    }

    #[test]
    fn cnrom_chr_switch() {
        let rom = synth_rom(3, 2, 4);
        let mut m = Cnrom::new(&rom);
        m.prg_write(0x8000, 1);
        assert_eq!(m.chr_read(0x0000), 64 + 1);
    }

    #[test]
    fn uxrom_prg_switch() {
        let rom = synth_rom(2, 8, 0);
        let mut m = Uxrom::new(&rom);
        m.prg_write(0x8000, 3);
        assert_eq!(m.prg_read(0x8000), 3);
        assert_eq!(m.prg_read(0xC000), 7); // last fixed
    }

    #[test]
    fn vrc4_prg_and_chr_banks() {
        let rom = synth_rom(23, 8, 8); // 128K PRG, 64K CHR
        let mut m = Vrc4::new(&rom);
        m.prg_write(0x8000, 5); // 8K bank 5 -> 16K synth bank 2
        assert_eq!(m.prg_read(0x8000), 2);
        m.prg_write(0xA000, 3); // 8K bank 3 -> 16K synth bank 1
        assert_eq!(m.prg_read(0xA000), 1);
        assert_eq!(m.prg_read(0xE000), 7); // last 8K fixed
        // VRC4e style CHR select (A2/A3): $B002 low, $B00C high
        m.prg_write(0xB002, 3);
        assert_eq!(m.chr_read(0x0400), 64); // 1K bank 3 -> 8K bank 0
        m.prg_write(0xB00C, 1);
        assert_eq!(m.chr_read(0x0400), 64 + 2); // bank 19 -> 8K bank 2
    }

    #[test]
    fn vrc4_swap_and_mirroring() {
        let rom = synth_rom(23, 8, 0);
        let mut m = Vrc4::new(&rom);
        m.prg_write(0x9000, 1); // horizontal
        assert_eq!(m.mirroring(), 0);
        m.prg_write(0x9000, 0); // vertical
        assert_eq!(m.mirroring(), 1);
        m.prg_write(0x9000, 2); // one-screen lower
        assert_eq!(m.mirroring(), 2);
        assert_eq!(m.name_table(0, false), Some(0));
        m.prg_write(0x9000, 3);
        assert_eq!(m.name_table(0, false), Some(1));
        // VRC4e writes the swap/WRAM control at $9008
        m.prg_write(0x8000, 5);
        assert_eq!(m.prg_read(0x8000), 2);
        m.prg_write(0x9008, 0x02); // swap $8000 and $C000
        assert_eq!(m.prg_read(0x8000), 7);
        assert_eq!(m.prg_read(0xC000), 2);
    }

    #[test]
    fn vrc4_irq_counts_cpu_cycles() {
        let rom = synth_rom(23, 8, 0);
        let mut m = Vrc4::new(&rom);
        assert!(!m.irq_active());
        m.prg_write(0xF000, 0x0C); // latch low
        m.prg_write(0xF004, 0x0F); // latch high (VRC4e)
        m.prg_write(0xF008, 0x06); // enable + cycle mode
        m.cpu_cycle(4); // FC -> FD -> FE -> FF -> reload + IRQ
        assert!(m.irq_active());
        m.prg_write(0xF00C, 0x00); // acknowledge
        assert!(!m.irq_active());
    }

    #[test]
    fn vrc4_mapper21_register_decode() {
        let rom = synth_rom(21, 16, 8); // 256K PRG, 64K CHR
        let mut m = Vrc4::new(&rom);
        m.prg_write(0x9002, 1); // VRC4a mirroring at $9002
        assert_eq!(m.mirroring(), 0); // horizontal
        m.prg_write(0xB002, 1); // CHR0 high at $B002
        assert_eq!(m.chr_read(0x0000), 64 + 2); // bank 16 -> 8K bank 2
        m.prg_write(0x8000, 5);
        assert_eq!(m.prg_read(0x8000), 2); // 8K bank 5 -> 16K bank 2
        m.prg_write(0x9004, 0x02); // VRC4a swap at $9004
        assert_eq!(m.prg_read(0x8000), 15); // fixed second-to-last 8K
        assert_eq!(m.prg_read(0xC000), 2); // switched bank now at $C000
    }

    #[test]
    fn vrc3_prg_and_16bit_irq() {
        let rom = synth_rom(73, 8, 0); // 128K PRG, CHR RAM
        let mut m = Vrc3::new(&rom);
        m.prg_write(0xF000, 3);
        assert_eq!(m.prg_read(0x8000), 3);
        assert_eq!(m.prg_read(0xC000), 7); // last 16K fixed
        m.prg_write(0x8000, 0x0E); // latch = $FFFE
        m.prg_write(0x9000, 0x0F);
        m.prg_write(0xA000, 0x0F);
        m.prg_write(0xB000, 0x0F);
        m.prg_write(0xC000, 0x02); // enable, 16-bit mode
        m.cpu_cycle(2); // FFFE -> FFFF -> overflow + IRQ
        assert!(m.irq_active());
        m.prg_write(0xD000, 0x00); // acknowledge
        assert!(!m.irq_active());
    }

    #[test]
    fn j87_chr_bank_selected_through_6000() {
        let rom = synth_rom(87, 2, 4); // 32K PRG, 32K CHR
        let mut m = J87::new(&rom);
        assert_eq!(m.chr_read(0x0000), 64);
        m.prg_ram_write(0x6000, 2);
        assert_eq!(m.chr_read(0x0000), 64 + 2);
        m.prg_ram_write(0x6000, 3);
        assert_eq!(m.chr_read(0x1FFF), 64 + 3);
        assert_eq!(m.prg_read(0x8000), 0);
        assert_eq!(m.prg_read(0xC000), 1);
    }

    #[test]
    fn rambo1_prg_modes_and_irq() {
        let rom = synth_rom(64, 8, 8); // 128K = 16 x 8K PRG, 64K CHR
        let mut m = Rambo1::new(&rom);
        m.prg_write(0x8000, 0x06); // select R6, mode 0
        m.prg_write(0x8001, 5);
        assert_eq!(m.prg_read(0x8000), 2); // 8K bank 5 -> 16K bank 2
        m.prg_write(0x8000, 0x07); // R7
        m.prg_write(0x8001, 3);
        assert_eq!(m.prg_read(0xA000), 1);
        m.prg_write(0x8000, 0x0F); // RF
        m.prg_write(0x8001, 9);
        assert_eq!(m.prg_read(0xC000), 4); // mode 0: RF at $C000
        m.prg_write(0x8000, 0x46); // mode 1 + R6
        assert_eq!(m.prg_read(0x8000), 4); // RF at $8000
        assert_eq!(m.prg_read(0xC000), 2); // R6 at $C000
        assert_eq!(m.prg_read(0xE000), 7); // last fixed
        m.prg_write(0xC000, 1); // latch
        m.prg_write(0xE001, 0); // enable
        m.prg_write(0xC001, 0); // scanline mode + reload
        m.scanline(0); // reload 1
        m.scanline(0); // 1 -> 0, IRQ
        assert!(m.irq_active());
        m.prg_write(0xE000, 0); // ack + disable
        assert!(!m.irq_active());
    }

    #[test]
    fn sunsoft3_banks_mirroring_and_irq() {
        let rom = synth_rom(67, 4, 4); // 64K PRG (4 x 16K), 32K CHR
        let mut m = Sunsoft3::new(&rom);
        m.prg_write(0xF800, 2);
        assert_eq!(m.prg_read(0x8000), 2);
        assert_eq!(m.prg_read(0xC000), 3); // last fixed
        m.prg_write(0x8800, 4); // 2K CHR slot 0
        assert_eq!(m.chr_read(0x0000), 64 + 1); // bank 4 -> 8K bank 1
        m.prg_write(0xE800, 0);
        assert_eq!(m.mirroring(), 1); // vertical
        m.prg_write(0xE800, 1);
        assert_eq!(m.mirroring(), 0); // horizontal
        m.prg_write(0xE800, 2);
        assert_eq!(m.name_table(0, false), Some(0));
        m.prg_write(0xC800, 0x00); // IRQ high
        m.prg_write(0xC800, 0x03); // IRQ low -> 3
        m.prg_write(0xD800, 0x10); // start counting
        m.cpu_cycle(4); // 3->2->1->0->wrap
        assert!(m.irq_active());
        m.prg_write(0x8000, 0); // ack
        assert!(!m.irq_active());
    }

    #[test]
    fn fme7_banks_mirroring_and_irq() {
        let rom = synth_rom(69, 8, 8); // 128K = 16 x 8K PRG, 64K CHR
        let mut m = Fme7::new(&rom);
        m.prg_write(0x8000, 0x09);
        m.prg_write(0xA000, 5);
        assert_eq!(m.prg_read(0x8000), 2);
        m.prg_write(0x8000, 0x0A);
        m.prg_write(0xA000, 3);
        assert_eq!(m.prg_read(0xA000), 1);
        assert_eq!(m.prg_read(0xE000), 7); // last fixed
        m.prg_write(0x8000, 0x00);
        m.prg_write(0xA000, 4);
        assert_eq!(m.chr_read(0x0000), 64); // 1K bank 4 -> 8K bank 0
        m.prg_write(0x8000, 0x0C);
        m.prg_write(0xA000, 0);
        assert_eq!(m.mirroring(), 0); // horizontal
        m.prg_write(0xA000, 1);
        assert_eq!(m.mirroring(), 1); // vertical
        m.prg_write(0xA000, 2);
        assert_eq!(m.name_table(0, false), Some(0));
        m.prg_write(0x8000, 0x0E);
        m.prg_write(0xA000, 0x02); // counter low
        m.prg_write(0x8000, 0x0F);
        m.prg_write(0xA000, 0x00); // counter high -> 2
        m.prg_write(0x8000, 0x0D);
        m.prg_write(0xA000, 0x81); // IRQ + counter enable
        m.cpu_cycle(3); // 2->1->0->wrap
        assert!(m.irq_active());
        m.prg_write(0x8000, 0x0D);
        m.prg_write(0xA000, 0x81); // ack
        assert!(!m.irq_active());
    }
}
