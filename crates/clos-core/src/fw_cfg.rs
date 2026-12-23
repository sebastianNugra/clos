//! Files that the person who starts the virtual machine passes to it.
//!
//! QEMU offers them through its `fw_cfg` device. This is how CLOS gets the keys
//! of AI services without having them in the ISO.

use alloc::vec::Vec;

/// Access to the device.
pub trait FirmwareConfig {
    /// Starts to read the item with this number from its beginning.
    fn select(&mut self, item: u16);
    /// Reads the next bytes of the item.
    fn read(&mut self, buffer: &mut [u8]);
}

const SIGNATURE: u16 = 0x0000;
const FILE_DIRECTORY: u16 = 0x0019;
const ENTRY_LENGTH: usize = 64;
/// More files than this are not listed by any real machine.
const MAX_FILES: u32 = 1024;

/// Whether the device is there at all.
pub fn is_present(device: &mut impl FirmwareConfig) -> bool {
    let mut signature = [0; 4];
    device.select(SIGNATURE);
    device.read(&mut signature);
    signature == *b"QEMU"
}

/// Reads a file, unless it is missing or larger than `limit`.
pub fn read_file(device: &mut impl FirmwareConfig, name: &str, limit: usize) -> Option<Vec<u8>> {
    let mut count = [0; 4];
    device.select(FILE_DIRECTORY);
    device.read(&mut count);
    for _ in 0..u32::from_be_bytes(count).min(MAX_FILES) {
        let mut entry = [0; ENTRY_LENGTH];
        device.read(&mut entry);
        let end = entry[8..].iter().position(|&byte| byte == 0).unwrap_or(56);
        if &entry[8..8 + end] != name.as_bytes() {
            continue;
        }
        let size = u32::from_be_bytes([entry[0], entry[1], entry[2], entry[3]]) as usize;
        if size > limit {
            return None;
        }
        let mut data = alloc::vec![0; size];
        device.select(u16::from_be_bytes([entry[4], entry[5]]));
        device.read(&mut data);
        return Some(data);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Items by number. Reading past the end gives zeros, as in QEMU.
    struct Fake {
        items: Vec<(u16, Vec<u8>)>,
        rest: Vec<u8>,
    }

    impl FirmwareConfig for Fake {
        fn select(&mut self, item: u16) {
            let found = self.items.iter().find(|(number, _)| *number == item);
            self.rest = found.map(|(_, data)| data.clone()).unwrap_or_default();
        }

        fn read(&mut self, buffer: &mut [u8]) {
            for byte in buffer {
                *byte = if self.rest.is_empty() {
                    0
                } else {
                    self.rest.remove(0)
                };
            }
        }
    }

    fn machine(files: &[(&str, &[u8])], count: u32) -> Fake {
        let mut directory = count.to_be_bytes().to_vec();
        let mut items = vec![(SIGNATURE, b"QEMU".to_vec())];
        for (index, (name, data)) in files.iter().enumerate() {
            let number = 0x20 + index as u16;
            directory.extend((data.len() as u32).to_be_bytes());
            directory.extend(number.to_be_bytes());
            directory.extend([0, 0]);
            let mut field = name.as_bytes().to_vec();
            field.resize(56, 0);
            directory.extend(field);
            items.push((number, data.to_vec()));
        }
        items.push((FILE_DIRECTORY, directory));
        Fake {
            items,
            rest: Vec::new(),
        }
    }

    #[test]
    fn finds_files_by_their_whole_name() {
        let mut device = machine(&[("opt/key-old", b"no"), ("opt/key", b"secret")], 2);
        assert!(is_present(&mut device));
        assert_eq!(read_file(&mut device, "opt/key", 100).unwrap(), b"secret");
        assert_eq!(read_file(&mut device, "opt/k", 100), None);
        assert_eq!(read_file(&mut device, "opt/key", 5), None, "too large");
    }

    #[test]
    fn a_missing_or_broken_device_is_harmless() {
        let mut nothing = Fake {
            items: Vec::new(),
            rest: Vec::new(),
        };
        assert!(!is_present(&mut nothing));
        assert_eq!(read_file(&mut nothing, "opt/key", 100), None);
        let mut endless = machine(&[("a", b"b")], u32::MAX);
        assert_eq!(read_file(&mut endless, "opt/key", 100), None);
    }
}
