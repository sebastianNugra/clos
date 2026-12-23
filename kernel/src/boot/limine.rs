//! Minimal bindings for the Limine boot protocol, base revision 6.
//!
//! The `limine` crate needs a nightly compiler, so CLOS declares the handful of
//! requests it uses. Layouts and identifiers follow the official specification:
//! <https://github.com/Limine-Bootloader/limine-protocol>.

use core::cell::UnsafeCell;
use core::ffi::{CStr, c_char};
use core::ptr;

const COMMON_MAGIC: [u64; 2] = [0xc7b1_dd30_df4c_8b88, 0x0a82_e883_a194_f07b];

/// Tag that tells the bootloader which protocol revision the kernel expects.
#[repr(C, align(8))]
pub struct BaseRevision(UnsafeCell<[u64; 3]>);

// SAFETY: the bootloader writes the tag before the kernel starts; from then on
// it is only read.
unsafe impl Sync for BaseRevision {}

impl BaseRevision {
    const fn new(revision: u64) -> Self {
        Self(UnsafeCell::new([
            0xf956_2b2d_5c95_a6c8,
            0x6a7b_3849_4453_6bdc,
            revision,
        ]))
    }

    /// The bootloader zeroes the third word when it supports the revision.
    pub fn is_supported(&self) -> bool {
        // SAFETY: in-bounds read of a live static. It is volatile because the
        // compiler cannot see the bootloader's write.
        unsafe { self.0.get().cast::<u64>().add(2).read_volatile() == 0 }
    }
}

/// A request that carries no parameters of its own.
#[repr(C, align(8))]
struct Request<R> {
    id: [u64; 4],
    revision: u64,
    response: UnsafeCell<*const R>,
}

// SAFETY: see `BaseRevision`.
unsafe impl<R> Sync for Request<R> {}

impl<R> Request<R> {
    const fn new(id: [u64; 2]) -> Self {
        Self {
            id: [COMMON_MAGIC[0], COMMON_MAGIC[1], id[0], id[1]],
            revision: 0,
            response: UnsafeCell::new(ptr::null()),
        }
    }

    fn response(&self) -> Option<&'static R> {
        // SAFETY: the pointer is null or points to a response of type `R` in
        // bootloader-reclaimable memory, which CLOS never reuses.
        unsafe { self.response.get().read_volatile().as_ref() }
    }
}

#[repr(C)]
struct BootloaderResponse {
    revision: u64,
    name: *const c_char,
    version: *const c_char,
}

#[repr(C)]
struct CmdlineResponse {
    revision: u64,
    cmdline: *const c_char,
}

/// Responses whose only payload is one 64-bit value.
#[repr(C)]
struct ValueResponse {
    revision: u64,
    value: u64,
}

#[repr(C)]
struct FramebufferResponse {
    revision: u64,
    count: u64,
    framebuffers: *const *const RawFramebuffer,
}

/// Fields shared by every revision of the framebuffer structure.
#[repr(C)]
pub struct RawFramebuffer {
    pub address: *mut u8,
    pub width: u64,
    pub height: u64,
    pub pitch: u64,
    pub bpp: u16,
    pub memory_model: u8,
    pub red_mask_size: u8,
    pub red_mask_shift: u8,
    pub green_mask_size: u8,
    pub green_mask_shift: u8,
    pub blue_mask_size: u8,
    pub blue_mask_shift: u8,
}

#[repr(C)]
struct ModuleResponse {
    revision: u64,
    count: u64,
    modules: *const *const RawFile,
}

/// The first fields of the file structure. CLOS does not use the others.
#[repr(C)]
struct RawFile {
    revision: u64,
    address: *const u8,
    size: u64,
    path: *const c_char,
}

#[repr(C)]
struct MemoryMapResponse {
    revision: u64,
    count: u64,
    entries: *const *const RawMemoryEntry,
}

#[repr(C)]
struct RawMemoryEntry {
    base: u64,
    length: u64,
    kind: u64,
}

macro_rules! limine_static {
    ($section:literal, $vis:vis $name:ident : $ty:ty = $value:expr) => {
        #[used]
        #[unsafe(link_section = $section)]
        $vis static $name: $ty = $value;
    };
}

limine_static!(".limine_requests.start", START_MARKER: [u64; 4] = [
    0xf6b8_f4b3_9de7_d1ae,
    0xfab9_1a69_40fc_b9cf,
    0x785c_6ed0_15d3_e316,
    0x181e_920a_7852_b9d9,
]);
limine_static!(".limine_requests.end", END_MARKER: [u64; 2] =
    [0xadc0_e053_1bb1_0d03, 0x9572_709f_3176_4c62]);

limine_static!(".limine_requests", pub BASE_REVISION: BaseRevision = BaseRevision::new(6));
limine_static!(".limine_requests", BOOTLOADER: Request<BootloaderResponse> =
    Request::new([0xf550_38d8_e2a1_202f, 0x2794_26fc_f5f5_9740]));
limine_static!(".limine_requests", CMDLINE: Request<CmdlineResponse> =
    Request::new([0x4b16_1536_e598_651e, 0xb390_ad4a_2f1f_303a]));
limine_static!(".limine_requests", FIRMWARE: Request<ValueResponse> =
    Request::new([0x8c2f_75d9_0bef_28a8, 0x7045_a468_8eac_00c3]));
limine_static!(".limine_requests", HHDM: Request<ValueResponse> =
    Request::new([0x48dc_f1cb_8ad2_b852, 0x6398_4e95_9a98_244b]));
limine_static!(".limine_requests", FRAMEBUFFER: Request<FramebufferResponse> =
    Request::new([0x9d58_27dc_d881_dd75, 0xa314_8604_f6fa_b11b]));
limine_static!(".limine_requests", MEMORY_MAP: Request<MemoryMapResponse> =
    Request::new([0x67cf_3d9d_378a_806f, 0xe304_acdf_c50c_3c62]));
limine_static!(".limine_requests", MODULES: Request<ModuleResponse> =
    Request::new([0x3e7e_2797_02be_32af, 0xca1c_4f3b_d128_0cee]));
limine_static!(".limine_requests", RSDP: Request<ValueResponse> =
    Request::new([0xc5e7_7b6b_397e_7b43, 0x2763_7845_accd_cf3c]));
limine_static!(".limine_requests", DATE_AT_BOOT: Request<ValueResponse> =
    Request::new([0x5027_46e1_84c0_88aa, 0xfbc5_ec83_e632_7893]));

/// What a range of physical memory is used for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryKind {
    Usable,
    Reserved,
    AcpiReclaimable,
    AcpiNvs,
    Bad,
    BootloaderReclaimable,
    Kernel,
    Framebuffer,
    ReservedMapped,
    Unknown(u64),
}

impl MemoryKind {
    const fn from_raw(raw: u64) -> Self {
        match raw {
            0 => Self::Usable,
            1 => Self::Reserved,
            2 => Self::AcpiReclaimable,
            3 => Self::AcpiNvs,
            4 => Self::Bad,
            5 => Self::BootloaderReclaimable,
            6 => Self::Kernel,
            7 => Self::Framebuffer,
            8 => Self::ReservedMapped,
            other => Self::Unknown(other),
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Usable => "usable",
            Self::Reserved => "reserved",
            Self::AcpiReclaimable => "ACPI reclaimable",
            Self::AcpiNvs => "ACPI NVS",
            Self::Bad => "bad memory",
            Self::BootloaderReclaimable => "bootloader",
            Self::Kernel => "kernel image",
            Self::Framebuffer => "framebuffer",
            Self::ReservedMapped => "firmware tables",
            Self::Unknown(_) => "unknown",
        }
    }
}

/// One entry of the physical memory map.
#[derive(Clone, Copy, Debug)]
pub struct MemoryRegion {
    pub base: u64,
    pub length: u64,
    pub kind: MemoryKind,
}

impl MemoryRegion {
    pub const fn end(&self) -> u64 {
        self.base.saturating_add(self.length)
    }
}

/// Reads a string owned by the bootloader. Rejects anything that is not UTF-8.
fn string(pointer: *const c_char) -> Option<&'static str> {
    if pointer.is_null() {
        return None;
    }
    // SAFETY: the protocol guarantees NUL-terminated strings in
    // bootloader-reclaimable memory, which CLOS never reuses.
    unsafe { CStr::from_ptr(pointer) }.to_str().ok()
}

pub fn bootloader() -> Option<(&'static str, &'static str)> {
    let response = BOOTLOADER.response()?;
    Some((string(response.name)?, string(response.version)?))
}

pub fn cmdline() -> Option<&'static str> {
    string(CMDLINE.response()?.cmdline)
}

pub fn firmware_type() -> Option<u64> {
    FIRMWARE.response().map(|response| response.value)
}

pub fn hhdm_offset() -> Option<u64> {
    HHDM.response().map(|response| response.value)
}

pub fn rsdp_address() -> Option<u64> {
    RSDP.response()
        .map(|response| response.value)
        .filter(|&address| address != 0)
}

pub fn boot_timestamp() -> Option<i64> {
    DATE_AT_BOOT
        .response()
        .map(|response| response.value as i64)
}

/// The first framebuffer, if there is one.
pub fn framebuffer() -> Option<&'static RawFramebuffer> {
    let response = FRAMEBUFFER.response()?;
    if response.count == 0 {
        return None;
    }
    // SAFETY: the array holds `count >= 1` valid pointers.
    unsafe { (*response.framebuffers).as_ref() }
}

/// Files that the bootloader loaded besides the kernel, with their paths. There
/// is no response if there are none.
pub fn modules() -> impl Iterator<Item = (&'static str, &'static [u8])> {
    let response = MODULES.response();
    let count = response.map_or(0, |response| response.count as usize);
    (0..count).filter_map(move |index| {
        // SAFETY: the array holds `count` valid pointers to structures that stay
        // alive for as long as the kernel runs.
        let file = unsafe { &**response?.modules.add(index) };
        // SAFETY: the address points to `size` bytes in the direct map. That
        // memory is of the same kind as the kernel image: CLOS maps it read-only
        // and never reuses it.
        let content = unsafe { core::slice::from_raw_parts(file.address, file.size as usize) };
        Some((string(file.path)?, content))
    })
}

/// Memory map entries, or `None` if the bootloader did not provide the map.
pub fn memory_regions() -> Option<impl Iterator<Item = MemoryRegion> + Clone> {
    let response = MEMORY_MAP.response()?;
    let entries = response.entries;
    Some((0..response.count as usize).map(move |index| {
        // SAFETY: the array holds `count` valid pointers to entries that stay
        // alive for as long as the kernel runs.
        let raw = unsafe { &**entries.add(index) };
        MemoryRegion {
            base: raw.base,
            length: raw.length,
            kind: MemoryKind::from_raw(raw.kind),
        }
    }))
}
