//! Shows a web page as plain text, over a connection that is encrypted and
//! verified.

#![no_std]
#![no_main]

use clos_chat::page;
use clos_programs::network::{Clos, TEST_ROOT};
use clos_programs::{entry, heap, println};

heap!(4 * 1024 * 1024);
entry!(main);

fn main(argument: &str) -> u8 {
    let address = argument.trim();
    let address = address.strip_prefix("https://").unwrap_or(address);
    if address.is_empty() {
        println!("Shows a page of the web as text. Example: fetch example.com");
        return 1;
    }
    match page::show(&mut Clos, address, TEST_ROOT) {
        Ok(()) => 0,
        Err(problem) => {
            println!("It did not work: {problem}.");
            1
        }
    }
}
