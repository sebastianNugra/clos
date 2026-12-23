# Third-party components

CLOS itself is under the [MIT license](LICENSE). It includes or uses the
following work of others. The ISO carries all these licenses in `/licenses`.

## Bootloader

[Limine](https://github.com/Limine-Bootloader/Limine) 12.12.0, BSD-2-Clause, by
Mintsuki and contributors. The official binaries are downloaded during the build
and copied to the ISO without changes, with their license and their own list of
third-party software.

## Fonts

[Roboto](https://github.com/googlefonts/roboto-3-classic) 3.016 and
[Roboto Mono](https://github.com/googlefonts/RobotoMono), under the SIL Open Font
License 1.1. The files and their licenses are in `crates/clos-ui/assets`. The
kernel contains glyphs rasterised from them.

## Libraries

The kernel and the programs contain open source libraries for Rust, besides
Rust's own `core`, `alloc` and `compiler_builtins` (MIT or Apache-2.0). The main
ones are:

| Library | Purpose | License |
| --- | --- | --- |
| x86_64, pic8259, uart_16550, pc-keyboard | Hardware | MIT or Apache-2.0 |
| linked_list_allocator, spin | Memory and locks | MIT, some also Apache-2.0 |
| virtio-drivers | Network card and randomness | MIT |
| smoltcp | TCP/IP, DHCP and DNS | 0BSD |
| rustls, rustls-webpki | TLS and certificates | Apache-2.0, MIT or ISC |
| rustls-rustcrypto and the RustCrypto libraries | Cryptography | MIT or Apache-2.0 |
| curve25519-dalek and related | Cryptography | BSD-3-Clause |
| webpki-roots | Certificate authorities trusted by Mozilla | CDLA-Permissive-2.0 |
| serde_json | JSON | MIT or Apache-2.0 |

`Cargo.lock` lists all of them with their exact versions. Every build collects
their full license texts in `/licenses/libraries.txt` of the ISO, and stops if a
library has a license that has not been reviewed.

fontdue and its dependencies are only used while building.

## Specifications and algorithms

The boot structures follow the
[Limine boot protocol](https://github.com/Limine-Bootloader/limine-protocol). The
conversion from days to dates follows
[Howard Hinnant's algorithm](https://howardhinnant.github.io/date_algorithms.html).
