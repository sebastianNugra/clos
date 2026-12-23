//! Software renderer and visual identity of CLOS.
//!
//! Draws into plain pixel buffers and knows nothing about the kernel, so it can
//! be tested on the development machine.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod art;
pub mod canvas;
pub mod color;
pub mod crash;
pub mod desktop;
pub mod font;
pub mod splash;
pub mod terminal;
pub mod theme;
