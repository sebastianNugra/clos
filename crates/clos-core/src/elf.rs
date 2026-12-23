//! Reads the executable files of programs.
//!
//! CLOS accepts a small part of the ELF format: static programs for x86_64 with
//! fixed addresses. The file is not trusted. Whatever [`parse`] returns fits the
//! area for programs, never mixes writing and executing, and is safe to load.

use alloc::vec::Vec;
use core::fmt;

use crate::paging::PAGE_SIZE;
use crate::program::{IMAGE_END, IMAGE_START, MAX_IMAGE_SIZE};

const HEADER_SIZE: usize = 64;
const PROGRAM_HEADER_SIZE: usize = 56;
const MAX_PROGRAM_HEADERS: usize = 16;

/// Why a file cannot be run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElfError {
    NotAnExecutable,
    /// For another machine, or of a kind that CLOS does not support.
    Unsupported,
    /// Something lies outside the file.
    Truncated,
    /// The headers contradict themselves or the rules for programs.
    Invalid,
    TooLarge,
    WritableCode,
    /// It does not start inside its own code.
    BadEntryPoint,
}

impl fmt::Display for ElfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ElfError::NotAnExecutable => "not a program",
            ElfError::Unsupported => "not a program for CLOS",
            ElfError::Truncated => "the program is incomplete",
            ElfError::Invalid => "the program is damaged",
            ElfError::TooLarge => "the program needs too much memory",
            ElfError::WritableCode => "the program could change its own code",
            ElfError::BadEntryPoint => "the program has no valid start",
        })
    }
}

/// A part of a program that goes into memory. The bytes after `data`, up to
/// `size`, are zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment<'a> {
    pub address: u64,
    pub size: u64,
    pub data: &'a [u8],
    pub writable: bool,
    pub executable: bool,
}

impl Segment<'_> {
    /// The pages that it occupies, as addresses of the first and past the last.
    pub fn pages(&self) -> (u64, u64) {
        let end = (self.address + self.size).next_multiple_of(PAGE_SIZE);
        (self.address / PAGE_SIZE * PAGE_SIZE, end)
    }
}

/// A checked program. Its segments are sorted and never share a page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Executable<'a> {
    pub entry: u64,
    pub segments: Vec<Segment<'a>>,
}

/// Checks a whole file and finds its segments.
pub fn parse(file: &[u8]) -> Result<Executable<'_>, ElfError> {
    const MAGIC: &[u8] = b"\x7fELF";
    /// 64 bits, little endian, version 1, no particular operating system.
    const IDENTITY: &[u8] = &[2, 1, 1, 0];
    const FIXED_ADDRESSES: u16 = 2;
    const X86_64: u16 = 62;

    if !file.starts_with(MAGIC) {
        return Err(ElfError::NotAnExecutable);
    }
    let header = Fields(file.get(..HEADER_SIZE).ok_or(ElfError::Truncated)?);
    if !file[MAGIC.len()..].starts_with(IDENTITY)
        || header.u16(16) != FIXED_ADDRESSES
        || header.u16(18) != X86_64
        || header.u32(20) != 1
    {
        return Err(ElfError::Unsupported);
    }
    if usize::from(header.u16(52)) != HEADER_SIZE
        || usize::from(header.u16(54)) != PROGRAM_HEADER_SIZE
    {
        return Err(ElfError::Invalid);
    }
    let entry = header.u64(24);
    let count = usize::from(header.u16(56));
    if count > MAX_PROGRAM_HEADERS {
        return Err(ElfError::Invalid);
    }
    let table = part(file, header.u64(32), (count * PROGRAM_HEADER_SIZE) as u64)?;

    let mut segments: Vec<Segment> = Vec::new();
    let mut next_free = IMAGE_START;
    let mut total = 0;
    for header in table.as_chunks::<PROGRAM_HEADER_SIZE>().0 {
        let Some(segment) = segment(file, &Fields(header))? else {
            continue;
        };
        let (start, end) = segment.pages();
        if start < next_free {
            return Err(ElfError::Invalid);
        }
        next_free = end;
        total += end - start;
        if total > MAX_IMAGE_SIZE {
            return Err(ElfError::TooLarge);
        }
        segments.push(segment);
    }
    let starts_in_code = segments.iter().any(|segment| {
        let code = segment.address..segment.address + segment.data.len() as u64;
        segment.executable && code.contains(&entry)
    });
    if !starts_in_code {
        return Err(ElfError::BadEntryPoint);
    }
    Ok(Executable { entry, segments })
}

/// Reads one program header. Returns `None` if there is nothing to load.
fn segment<'a>(file: &'a [u8], header: &Fields) -> Result<Option<Segment<'a>>, ElfError> {
    const UNUSED: u32 = 0;
    const LOAD: u32 = 1;
    const NOTE: u32 = 4;
    const HEADERS: u32 = 6;
    const STACK: u32 = 0x6474_e551;
    const EXECUTE: u32 = 1;
    const WRITE: u32 = 2;

    match header.u32(0) {
        LOAD => {}
        // These only carry information. The stack is never executable, whatever
        // the file asks for.
        UNUSED | NOTE | HEADERS | STACK => return Ok(None),
        // Among others, everything that dynamic linking needs.
        _ => return Err(ElfError::Unsupported),
    }
    let flags = header.u32(4);
    let address = header.u64(16);
    let size = header.u64(40);
    let data = part(file, header.u64(8), header.u64(32))?;
    if size == 0 && data.is_empty() {
        return Ok(None);
    }
    let end = address.checked_add(size).ok_or(ElfError::Invalid)?;
    if data.len() as u64 > size || address < IMAGE_START || end > IMAGE_END {
        return Err(ElfError::Invalid);
    }
    let writable = flags & WRITE != 0;
    let executable = flags & EXECUTE != 0;
    if writable && executable {
        return Err(ElfError::WritableCode);
    }
    Ok(Some(Segment {
        address,
        size,
        data,
        writable,
        executable,
    }))
}

/// A part of the file, or an error if the file is too short.
fn part(file: &[u8], offset: u64, length: u64) -> Result<&[u8], ElfError> {
    let range = || {
        let start = usize::try_from(offset).ok()?;
        let end = start.checked_add(usize::try_from(length).ok()?)?;
        file.get(start..end)
    };
    range().ok_or(ElfError::Truncated)
}

/// Little-endian numbers at fixed places of a header. Callers only use offsets
/// that lie inside the size they checked.
struct Fields<'a>(&'a [u8]);

impl Fields<'_> {
    fn bytes<const N: usize>(&self, offset: usize) -> [u8; N] {
        let mut bytes = [0; N];
        bytes.copy_from_slice(&self.0[offset..offset + N]);
        bytes
    }

    fn u16(&self, offset: usize) -> u16 {
        u16::from_le_bytes(self.bytes(offset))
    }

    fn u32(&self, offset: usize) -> u32 {
        u32::from_le_bytes(self.bytes(offset))
    }

    fn u64(&self, offset: usize) -> u64 {
        u64::from_le_bytes(self.bytes(offset))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const READ: u32 = 4;
    const CODE: u32 = READ | 1;
    const DATA: u32 = READ | 2;

    #[derive(Clone)]
    struct Header {
        kind: u32,
        flags: u32,
        address: u64,
        data: Vec<u8>,
        size: u64,
    }

    fn load(flags: u32, address: u64, data: &[u8], size: u64) -> Header {
        Header {
            kind: 1,
            flags,
            address,
            data: data.to_vec(),
            size,
        }
    }

    fn build(entry: u64, headers: &[Header]) -> Vec<u8> {
        let mut file = b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0".to_vec();
        file.extend(2u16.to_le_bytes());
        file.extend(62u16.to_le_bytes());
        file.extend(1u32.to_le_bytes());
        for value in [entry, HEADER_SIZE as u64, 0] {
            file.extend(value.to_le_bytes());
        }
        file.extend(0u32.to_le_bytes());
        for value in [64, 56, headers.len() as u16, 0, 0, 0] {
            file.extend(value.to_le_bytes());
        }
        let mut offset = HEADER_SIZE + headers.len() * PROGRAM_HEADER_SIZE;
        for header in headers {
            file.extend(header.kind.to_le_bytes());
            file.extend(header.flags.to_le_bytes());
            let length = header.data.len() as u64;
            for value in [
                offset as u64,
                header.address,
                header.address,
                length,
                header.size,
                PAGE_SIZE,
            ] {
                file.extend(value.to_le_bytes());
            }
            offset += header.data.len();
        }
        headers.iter().for_each(|header| file.extend(&header.data));
        file
    }

    fn typical() -> Vec<Header> {
        vec![
            load(CODE, IMAGE_START, &[0xc3; 20], 20),
            load(READ, IMAGE_START + 0x1000, b"constants", 9),
            load(DATA, IMAGE_START + 0x2010, b"data", 0x3000),
        ]
    }

    fn error_of(headers: &[Header]) -> ElfError {
        parse(&build(IMAGE_START, headers)).unwrap_err()
    }

    /// Everything that the kernel relies on when it loads a program.
    fn assert_safe(program: &Executable) {
        let mut previous = IMAGE_START;
        let mut total = 0;
        for segment in &program.segments {
            let (start, end) = segment.pages();
            assert!(start >= previous && start < end && end <= IMAGE_END);
            assert!(segment.data.len() as u64 <= segment.size);
            assert!(!(segment.writable && segment.executable));
            previous = end;
            total += end - start;
        }
        assert!(total <= MAX_IMAGE_SIZE);
        assert!(program.segments.iter().any(|segment| segment.executable
            && (segment.address..segment.address + segment.size).contains(&program.entry)));
    }

    #[test]
    fn typical_program() {
        let file = build(IMAGE_START + 4, &typical());
        let program = parse(&file).unwrap();
        assert_safe(&program);
        assert_eq!(program.entry, IMAGE_START + 4);
        let [code, constants, data] = program.segments[..] else {
            panic!("{program:?}");
        };
        assert!(code.executable && !code.writable);
        assert_eq!(code.data, [0xc3; 20]);
        assert!(!constants.executable && !constants.writable);
        assert!(data.writable && !data.executable);
        assert_eq!((data.data, data.size), (&b"data"[..], 0x3000));
        assert_eq!(data.pages(), (IMAGE_START + 0x2000, IMAGE_START + 0x6000));
    }

    #[test]
    fn informative_headers_are_skipped() {
        let mut headers = typical();
        for kind in [0, 4, 6, 0x6474_e551] {
            let mut header = load(7, 0, b"", u64::MAX);
            header.kind = kind;
            headers.insert(1, header);
        }
        let file = build(IMAGE_START, &headers);
        assert_eq!(parse(&file).unwrap().segments.len(), 3);
    }

    #[test]
    fn other_files_are_not_programs() {
        for file in [&b""[..], b"\x7f", b"#!/bin/sh\n", b"CLOS 0.2.0\n"] {
            assert_eq!(parse(file), Err(ElfError::NotAnExecutable));
        }
    }

    #[test]
    fn other_formats_are_unsupported() {
        let good = build(IMAGE_START, &typical());
        // 32 bits, big endian, unknown version, object file, position
        // independent, another machine.
        for (offset, value) in [(4, 1), (5, 2), (6, 9), (16, 1), (16, 3), (18, 3)] {
            let mut file = good.clone();
            file[offset] = value;
            assert_eq!(parse(&file), Err(ElfError::Unsupported), "{offset}");
        }
        for kind in [2, 3, 7, 0x7000_0000] {
            let mut headers = typical();
            headers[1].kind = kind;
            assert_eq!(error_of(&headers), ElfError::Unsupported, "{kind}");
        }
    }

    #[test]
    fn every_truncation_is_noticed() {
        let file = build(IMAGE_START, &typical());
        assert!(parse(&file).is_ok());
        for length in 0..file.len() {
            assert!(parse(&file[..length]).is_err(), "{length}");
        }
    }

    #[test]
    fn programs_stay_in_their_area() {
        for (address, size) in [
            (0, 20),
            (IMAGE_START - 1, 20),
            (IMAGE_END - 19, 20),
            (0xffff_ffff_8000_0000, 20),
            (0xffff_8000_0000_0000, 20),
            (u64::MAX - 5, 20),
            (IMAGE_START, u64::MAX),
            (IMAGE_START, IMAGE_END),
        ] {
            let segment = load(CODE, address, &[0xc3; 20], size);
            assert_eq!(error_of(&[segment]), ElfError::Invalid, "{address:#x}");
        }
        let segment = load(CODE, IMAGE_START, &[0xc3; 20], 19);
        assert_eq!(error_of(&[segment]), ElfError::Invalid);
    }

    #[test]
    fn segments_cannot_overlap_or_share_a_page() {
        for address in [
            IMAGE_START,
            IMAGE_START + 0x1000,
            IMAGE_START + 0x1fff,
            IMAGE_START + 0x5fff,
        ] {
            let mut headers = typical();
            headers.push(load(CODE, address, &[0xc3], 1));
            assert_eq!(error_of(&headers), ElfError::Invalid, "{address:#x}");
        }
    }

    #[test]
    fn code_cannot_be_writable() {
        let mut headers = typical();
        headers[0].flags = 7;
        assert_eq!(error_of(&headers), ElfError::WritableCode);
    }

    #[test]
    fn memory_is_limited() {
        let with_size = |size| {
            build(
                IMAGE_START,
                &[
                    load(CODE, IMAGE_START, &[0xc3], 1),
                    load(DATA, IMAGE_START + 0x1000, b"", size),
                ],
            )
        };
        assert!(parse(&with_size(MAX_IMAGE_SIZE - PAGE_SIZE)).is_ok());
        assert_eq!(parse(&with_size(MAX_IMAGE_SIZE)), Err(ElfError::TooLarge));
    }

    #[test]
    fn the_start_must_be_code() {
        for entry in [
            0,
            IMAGE_START - 1,
            IMAGE_START + 20,
            IMAGE_START + 0x1000,
            IMAGE_START + 0x2010,
            u64::MAX,
        ] {
            let file = build(entry, &typical());
            assert_eq!(parse(&file), Err(ElfError::BadEntryPoint), "{entry:#x}");
        }
        assert_eq!(error_of(&[]), ElfError::BadEntryPoint);
        // Memory that starts out as zeros is not code of the file.
        let file = build(IMAGE_START + 5, &[load(CODE, IMAGE_START, &[0xc3], 100)]);
        assert_eq!(parse(&file), Err(ElfError::BadEntryPoint));
    }

    /// Any single damaged byte in the headers, with every possible value.
    #[test]
    fn damaged_headers_are_rejected_or_harmless() {
        let good = build(IMAGE_START, &typical());
        let headers = HEADER_SIZE + 3 * PROGRAM_HEADER_SIZE;
        for offset in 0..headers {
            for value in 0..=u8::MAX {
                let mut file = good.clone();
                file[offset] = value;
                if let Ok(program) = parse(&file) {
                    assert_safe(&program);
                }
            }
        }
    }

    /// Extreme values in every field of 8 bytes, alone and in pairs.
    #[test]
    fn extreme_numbers_are_rejected_or_harmless() {
        let good = build(IMAGE_START, &typical());
        let headers = HEADER_SIZE + 3 * PROGRAM_HEADER_SIZE;
        let fields: Vec<usize> = (16..headers).step_by(8).collect();
        let values = [
            0,
            1,
            IMAGE_START,
            IMAGE_END,
            1 << 47,
            1 << 63,
            u64::MAX - 0xfff,
            u64::MAX,
        ];
        for &first in &fields {
            for &second in &fields {
                for a in values {
                    for b in values {
                        let mut file = good.clone();
                        file[first..first + 8].copy_from_slice(&a.to_le_bytes());
                        file[second..second + 8].copy_from_slice(&b.to_le_bytes());
                        if let Ok(program) = parse(&file) {
                            assert_safe(&program);
                        }
                    }
                }
            }
        }
    }
}
