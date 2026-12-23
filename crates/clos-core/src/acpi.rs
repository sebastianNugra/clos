//! Just enough ACPI to turn the machine off and restart it.
//!
//! The tables come from firmware, so they are treated as untrusted input:
//! every length and checksum is verified and nothing here can panic.

/// Gives access to physical memory that holds firmware tables.
pub trait TableMemory {
    /// Returns `length` bytes at a physical `address`, or `None` if the range
    /// is not known to be safe to read.
    fn read(&self, address: u64, length: usize) -> Option<&[u8]>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AcpiError {
    /// The root pointer is missing, damaged or not readable.
    BadRootPointer,
    /// The table that lists all others is damaged or not readable.
    BadRootTable,
    /// There is no usable fixed description table.
    NoFixedTable,
}

/// An I/O port write that performs an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PortWrite {
    pub port: u16,
    pub value: u8,
}

/// How to enter the soft-off state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoftOff {
    pub control_a: u16,
    pub control_b: Option<u16>,
    pub sleep_type_a: u8,
    pub sleep_type_b: u8,
    /// Switches the machine from legacy to ACPI mode, where needed.
    pub enable: Option<PortWrite>,
}

/// Power features found in the ACPI tables.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PowerFeatures {
    pub soft_off: Option<SoftOff>,
    pub reset: Option<PortWrite>,
}

const HEADER_LENGTH: usize = 36;
/// Larger tables are considered damaged.
const MAX_TABLE_LENGTH: usize = 4 * 1024 * 1024;
const ADDRESS_SPACE_IO: u8 = 1;

/// Reads the ACPI tables starting from the physical address of the root pointer.
pub fn power_features(memory: &impl TableMemory, rsdp: u64) -> Result<PowerFeatures, AcpiError> {
    let fadt = find_table(memory, rsdp, b"FACP")?.ok_or(AcpiError::NoFixedTable)?;
    Ok(PowerFeatures {
        soft_off: soft_off(memory, fadt),
        reset: reset(fadt),
    })
}

fn find_table<'m>(
    memory: &'m impl TableMemory,
    rsdp: u64,
    signature: &[u8; 4],
) -> Result<Option<&'m [u8]>, AcpiError> {
    let root = memory.read(rsdp, 20).ok_or(AcpiError::BadRootPointer)?;
    if !root.starts_with(b"RSD PTR ") || !checksum_ok(root) {
        return Err(AcpiError::BadRootPointer);
    }
    let extended = if root[15] >= 2 {
        memory
            .read(rsdp, 36)
            .filter(|bytes| checksum_ok(bytes))
            .and_then(|bytes| u64_at(bytes, 24))
            .filter(|&address| address != 0)
    } else {
        None
    };
    let (address, entry_size) = match extended {
        Some(address) => (address, 8),
        None => {
            let address = u32_at(root, 16).ok_or(AcpiError::BadRootPointer)?;
            (u64::from(address), 4)
        }
    };
    let expected: &[u8; 4] = if entry_size == 8 { b"XSDT" } else { b"RSDT" };
    let table = read_table(memory, address)
        .filter(|table| table.starts_with(expected))
        .ok_or(AcpiError::BadRootTable)?;
    Ok(table[HEADER_LENGTH..]
        .chunks_exact(entry_size)
        .filter_map(|entry| match entry_size {
            8 => u64_at(entry, 0),
            _ => u32_at(entry, 0).map(u64::from),
        })
        .filter_map(|address| read_table(memory, address))
        .find(|table| table.starts_with(signature)))
}

/// Reads a whole table, checking its length and checksum.
fn read_table(memory: &impl TableMemory, address: u64) -> Option<&[u8]> {
    let header = memory.read(address, HEADER_LENGTH)?;
    let length = u32_at(header, 4)? as usize;
    if !(HEADER_LENGTH..=MAX_TABLE_LENGTH).contains(&length) {
        return None;
    }
    memory
        .read(address, length)
        .filter(|table| checksum_ok(table))
}

fn soft_off(memory: &impl TableMemory, fadt: &[u8]) -> Option<SoftOff> {
    let control_a = port(u32_at(fadt, 64)?)?;
    let control_b = u32_at(fadt, 68).and_then(port);
    let dsdt_address = u64_at(fadt, 140)
        .filter(|&address| address != 0)
        .or_else(|| u32_at(fadt, 40).map(u64::from))?;
    let (sleep_type_a, sleep_type_b) = find_s5(read_table(memory, dsdt_address)?)?;
    let enable = match (port(u32_at(fadt, 48)?), *fadt.get(52)?) {
        (Some(port), value) if value != 0 => Some(PortWrite { port, value }),
        _ => None,
    };
    Some(SoftOff {
        control_a,
        control_b,
        sleep_type_a,
        sleep_type_b,
        enable,
    })
}

fn reset(fadt: &[u8]) -> Option<PortWrite> {
    const RESET_SUPPORTED: u32 = 1 << 10;
    if u32_at(fadt, 112)? & RESET_SUPPORTED == 0 || *fadt.get(116)? != ADDRESS_SPACE_IO {
        return None;
    }
    let port = u16::try_from(u64_at(fadt, 120)?).ok().filter(|&p| p != 0)?;
    let value = *fadt.get(128)?;
    Some(PortWrite { port, value })
}

/// Finds the sleep type values for soft-off in the bytecode of the DSDT.
///
/// This looks for the definition `Name (_S5, Package () { a, b, ... })` with
/// constant values instead of interpreting the bytecode, which covers the way
/// firmware writes it in practice.
fn find_s5(dsdt: &[u8]) -> Option<(u8, u8)> {
    const NAME_OP: u8 = 0x08;
    const PACKAGE_OP: u8 = 0x12;
    let code = &dsdt[HEADER_LENGTH..];
    code.windows(4).enumerate().find_map(|(at, window)| {
        if window != b"_S5_" {
            return None;
        }
        let before = &code[..at];
        let named = before.ends_with(&[NAME_OP]) || before.ends_with(&[NAME_OP, b'\\']);
        let rest = &code[at + 4..];
        if !named || *rest.first()? != PACKAGE_OP {
            return None;
        }
        // The two top bits say how many more bytes the package length takes.
        let length_bytes = 1 + usize::from(*rest.get(1)? >> 6);
        let elements = rest.get(1 + length_bytes..)?;
        let count = *elements.first()?;
        let (a, used) = small_integer(elements.get(1..)?)?;
        let b = if count >= 2 {
            small_integer(elements.get(1 + used..)?)?.0
        } else {
            a
        };
        (a <= 7 && b <= 7).then_some((a, b))
    })
}

/// Decodes a constant that fits in a byte. Returns it with its encoded size.
fn small_integer(code: &[u8]) -> Option<(u8, usize)> {
    match *code.first()? {
        value @ (0 | 1) => Some((value, 1)),
        0x0a => Some((*code.get(1)?, 2)),
        _ => None,
    }
}

fn port(value: u32) -> Option<u16> {
    u16::try_from(value).ok().filter(|&port| port != 0)
}

fn checksum_ok(bytes: &[u8]) -> bool {
    bytes.iter().fold(0u8, |sum, &byte| sum.wrapping_add(byte)) == 0
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    let field = bytes.get(offset..offset + 4)?;
    Some(u32::from_le_bytes(field.try_into().ok()?))
}

fn u64_at(bytes: &[u8], offset: usize) -> Option<u64> {
    let field = bytes.get(offset..offset + 8)?;
    Some(u64::from_le_bytes(field.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Memory(Vec<u8>);

    impl TableMemory for Memory {
        fn read(&self, address: u64, length: usize) -> Option<&[u8]> {
            let start = usize::try_from(address).ok()?;
            self.0.get(start..start.checked_add(length)?)
        }
    }

    const RSDP: usize = 0x100;
    const XSDT: usize = 0x200;
    const FADT: usize = 0x400;
    const DSDT: usize = 0x800;

    fn fix_checksum(bytes: &mut [u8], at: usize) {
        bytes[at] = 0;
        let sum = bytes.iter().fold(0u8, |sum, &byte| sum.wrapping_add(byte));
        bytes[at] = 0u8.wrapping_sub(sum);
    }

    fn put(memory: &mut [u8], at: usize, bytes: &[u8]) {
        memory[at..at + bytes.len()].copy_from_slice(bytes);
    }

    fn table(signature: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut table = vec![0; HEADER_LENGTH];
        table[..4].copy_from_slice(signature);
        table.extend_from_slice(body);
        let length = table.len() as u32;
        table[4..8].copy_from_slice(&length.to_le_bytes());
        fix_checksum(&mut table, 9);
        table
    }

    /// Tables shaped like the ones QEMU provides for the q35 machine.
    fn machine(s5: &[u8]) -> Memory {
        let mut memory = vec![0; 0x1000];
        let mut rsdp = vec![0; 36];
        rsdp[..8].copy_from_slice(b"RSD PTR ");
        rsdp[15] = 2;
        rsdp[20..24].copy_from_slice(&36u32.to_le_bytes());
        rsdp[24..32].copy_from_slice(&(XSDT as u64).to_le_bytes());
        fix_checksum(&mut rsdp[..20], 8);
        fix_checksum(&mut rsdp, 32);
        put(&mut memory, RSDP, &rsdp);
        put(
            &mut memory,
            XSDT,
            &table(b"XSDT", &(FADT as u64).to_le_bytes()),
        );

        let mut fadt = vec![0; 244 - HEADER_LENGTH];
        let mut set = |offset: usize, bytes: &[u8]| put(&mut fadt, offset - HEADER_LENGTH, bytes);
        set(48, &0xb2u32.to_le_bytes());
        set(52, &[2]);
        set(64, &0x604u32.to_le_bytes());
        set(112, &(1u32 << 10).to_le_bytes());
        set(116, &[ADDRESS_SPACE_IO, 8, 0, 0]);
        set(120, &0xcf9u64.to_le_bytes());
        set(128, &[0x0f]);
        set(140, &(DSDT as u64).to_le_bytes());
        put(&mut memory, FADT, &table(b"FACP", &fadt));
        put(&mut memory, DSDT, &table(b"DSDT", s5));
        Memory(memory)
    }

    const S5_ZERO: &[u8] = &[
        0xa0, 0x08, b'_', b'S', b'5', b'_', 0x12, 0x06, 0x04, 0x00, 0x00, 0x00, 0x00,
    ];

    #[test]
    fn finds_soft_off_and_reset() {
        let features = power_features(&machine(S5_ZERO), RSDP as u64).unwrap();
        assert_eq!(
            features.soft_off,
            Some(SoftOff {
                control_a: 0x604,
                control_b: None,
                sleep_type_a: 0,
                sleep_type_b: 0,
                enable: Some(PortWrite {
                    port: 0xb2,
                    value: 2
                }),
            })
        );
        let reset = PortWrite {
            port: 0xcf9,
            value: 0x0f,
        };
        assert_eq!(features.reset, Some(reset));
    }

    #[test]
    fn decodes_byte_prefixes_long_packages_and_root_names() {
        let s5 = &[
            0x08, b'\\', b'_', b'S', b'5', b'_', 0x12, 0x47, 0x00, 0x04, 0x0a, 0x05, 0x0a, 0x07,
            0x00, 0x00,
        ];
        let features = power_features(&machine(s5), RSDP as u64).unwrap();
        let soft_off = features.soft_off.unwrap();
        assert_eq!((soft_off.sleep_type_a, soft_off.sleep_type_b), (5, 7));
    }

    #[test]
    fn missing_or_truncated_s5_disables_soft_off_only() {
        for s5 in [&b"nothing"[..], &S5_ZERO[..6], &S5_ZERO[..9], b"_S5_"] {
            let features = power_features(&machine(s5), RSDP as u64).unwrap();
            assert_eq!(features.soft_off, None);
            assert!(features.reset.is_some());
        }
    }

    #[test]
    fn damaged_tables_are_rejected() {
        let corrupt = |at: usize| {
            let mut memory = machine(S5_ZERO);
            memory.0[at] ^= 0xff;
            power_features(&memory, RSDP as u64)
        };
        assert_eq!(corrupt(RSDP + 10), Err(AcpiError::BadRootPointer));
        assert_eq!(corrupt(XSDT + 10), Err(AcpiError::BadRootTable));
        assert_eq!(corrupt(FADT + 60), Err(AcpiError::NoFixedTable));
        assert_eq!(corrupt(DSDT + 40).unwrap().soft_off, None);
        let unreadable = Memory(Vec::new());
        assert_eq!(
            power_features(&unreadable, u64::MAX),
            Err(AcpiError::BadRootPointer)
        );
    }

    #[test]
    fn absurd_lengths_are_rejected() {
        let mut memory = machine(S5_ZERO);
        put(&mut memory.0, FADT + 4, &u32::MAX.to_le_bytes());
        assert_eq!(
            power_features(&memory, RSDP as u64),
            Err(AcpiError::NoFixedTable)
        );
    }
}
