//! A chat with Claude, by Anthropic.

#![no_std]
#![no_main]

use clos_chat::chat;
use clos_chat::provider::Provider;
use clos_programs::network::{Clos, TEST_ROOT};
use clos_programs::{entry, heap};

heap!(4 * 1024 * 1024);
entry!(main);

fn main(_: &str) -> u8 {
    chat::run(&mut Clos, Provider::Claude, TEST_ROOT)
}
