//! Boot protocol boundary: everything CLOS learns from Limine enters here.
//!
//! The pointers handed over by the bootloader are only dereferenced in this
//! module, which turns them into checked, plain Rust values for the kernel.

pub mod limine;

use limine::{BASE_REVISION, MemoryKind, MemoryRegion};

/// Which firmware started the bootloader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Firmware {
    Bios,
    Uefi32,
    Uefi64,
    Unknown,
}

impl Firmware {
    pub const fn name(self) -> &'static str {
        match self {
            Firmware::Bios => "BIOS",
            Firmware::Uefi32 => "UEFI (32-bit)",
            Firmware::Uefi64 => "UEFI",
            Firmware::Unknown => "unknown",
        }
    }
}

/// Linear framebuffer description, already validated.
#[derive(Clone, Copy, Debug)]
pub struct FramebufferInfo {
    pub address: *mut u8,
    pub width: usize,
    pub height: usize,
    /// Bytes per scanline.
    pub pitch: usize,
    pub red_shift: u8,
    pub green_shift: u8,
    pub blue_shift: u8,
}

// SAFETY: the address is a plain device mapping that is valid on every CPU.
// Synchronising access to it is the job of its users.
unsafe impl Send for FramebufferInfo {}
unsafe impl Sync for FramebufferInfo {}

/// Why there is no usable framebuffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FramebufferError {
    NotProvided,
    UnsupportedFormat,
}

/// Everything the kernel needs to know about how it was booted.
pub struct BootInfo {
    pub bootloader_name: &'static str,
    pub bootloader_version: &'static str,
    pub firmware: Firmware,
    pub cmdline: &'static str,
    pub hhdm_offset: u64,
    pub framebuffer: Result<FramebufferInfo, FramebufferError>,
    /// Virtual address of the ACPI root pointer, if the firmware has one.
    pub rsdp: Option<u64>,
    /// Wall-clock time at boot, in seconds since the Unix epoch.
    pub boot_timestamp: Option<i64>,
}

/// Fatal problems with the information provided by the bootloader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootError {
    UnsupportedBaseRevision,
    MissingHhdm,
    MissingMemoryMap,
}

impl BootInfo {
    /// Reads and validates the bootloader's responses.
    pub fn collect() -> Result<Self, BootError> {
        if !BASE_REVISION.is_supported() {
            return Err(BootError::UnsupportedBaseRevision);
        }
        let hhdm_offset = limine::hhdm_offset().ok_or(BootError::MissingHhdm)?;
        if limine::memory_regions().is_none() {
            return Err(BootError::MissingMemoryMap);
        }
        let (bootloader_name, bootloader_version) =
            limine::bootloader().unwrap_or(("unknown", "unknown"));
        Ok(Self {
            bootloader_name,
            bootloader_version,
            firmware: match limine::firmware_type() {
                Some(0) => Firmware::Bios,
                Some(1) => Firmware::Uefi32,
                Some(2) => Firmware::Uefi64,
                _ => Firmware::Unknown,
            },
            cmdline: limine::cmdline().unwrap_or(""),
            hhdm_offset,
            framebuffer: framebuffer(),
            rsdp: limine::rsdp_address(),
            boot_timestamp: limine::boot_timestamp(),
        })
    }

    /// Whether `flag` appears as a word of its own on the kernel command line.
    pub fn has_flag(&self, flag: &str) -> bool {
        self.cmdline
            .split_ascii_whitespace()
            .any(|word| word == flag)
    }

    /// Value of a `key=value` word on the kernel command line.
    pub fn option(&self, key: &str) -> Option<&'static str> {
        self.cmdline
            .split_ascii_whitespace()
            .find_map(|word| word.strip_prefix(key)?.strip_prefix('='))
    }
}

/// Memory map entries, sorted by base address.
pub fn memory_map() -> impl Iterator<Item = MemoryRegion> + Clone {
    limine::memory_regions().into_iter().flatten()
}

/// Names and contents of the programs on the ISO, as far as they are readable.
pub fn programs() -> impl Iterator<Item = (&'static str, &'static [u8])> {
    limine::modules().map(|(path, content)| {
        let name = path.rsplit('/').next().unwrap_or(path);
        (name, content)
    })
}

/// Whether `[address, address + length)` lies inside one region that the
/// bootloader mapped in the direct map and that may hold firmware tables.
pub fn is_mapped_table(address: u64, length: u64) -> bool {
    let Some(end) = address.checked_add(length) else {
        return false;
    };
    memory_map().any(|region| {
        matches!(
            region.kind,
            MemoryKind::AcpiReclaimable | MemoryKind::AcpiNvs | MemoryKind::ReservedMapped
        ) && address >= region.base
            && end <= region.end()
    })
}

fn framebuffer() -> Result<FramebufferInfo, FramebufferError> {
    const MEMORY_MODEL_RGB: u8 = 1;
    let raw = limine::framebuffer().ok_or(FramebufferError::NotProvided)?;
    let eight_bit_channels =
        raw.red_mask_size == 8 && raw.green_mask_size == 8 && raw.blue_mask_size == 8;
    let sane_geometry = (320..=16384).contains(&raw.width)
        && (200..=16384).contains(&raw.height)
        && raw.pitch >= raw.width * 4
        && raw.pitch % 4 == 0;
    if raw.address.is_null()
        || raw.bpp != 32
        || raw.memory_model != MEMORY_MODEL_RGB
        || !eight_bit_channels
        || !sane_geometry
    {
        return Err(FramebufferError::UnsupportedFormat);
    }
    Ok(FramebufferInfo {
        address: raw.address,
        width: raw.width as usize,
        height: raw.height as usize,
        pitch: raw.pitch as usize,
        red_shift: raw.red_mask_shift,
        green_shift: raw.green_mask_shift,
        blue_shift: raw.blue_mask_shift,
    })
}
