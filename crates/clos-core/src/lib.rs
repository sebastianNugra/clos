//! Hardware-independent parts of CLOS.
//!
//! Nothing in this crate touches hardware or uses `unsafe`, so all of it can be
//! tested on the development machine with `cargo test`.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod acpi;
pub mod appearance;
pub mod assistant;
pub mod credentials;
pub mod elf;
pub mod files;
pub mod format;
pub mod frames;
pub mod fw_cfg;
pub mod grants;
pub mod input;
pub mod keyboard;
pub mod line;
pub mod paging;
pub mod program;
pub mod queue;
pub mod ramfs;
pub mod random;
pub mod security;
pub mod shell;
pub mod syscall;
pub mod system;
pub mod terminal;
pub mod vfs;
