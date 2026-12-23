//! Talks to AI services over encrypted connections.
//!
//! This is the logic of the chat programs. It does not know how data gets to the
//! network, so it can be tested on the development machine.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod chat;
pub mod http;
pub mod page;
pub mod provider;
pub mod sse;
pub mod tls;
pub mod wrap;
