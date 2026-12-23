//! Hardware-independent parts of CLOS.
//!
//! Nothing in this crate touches hardware or uses `unsafe`, so all of it can be
//! tested on the development machine with `cargo test`.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod acpi;
pub mod frames;
pub mod input;
pub mod queue;
