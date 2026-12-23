# Development guide

## Setup

Linux, or Ubuntu under WSL. Tested with Ubuntu 26.04, QEMU 10.2 and Rust 1.100.1.

```sh
sudo apt-get install gcc make curl python3 qemu-system-x86 ovmf xorriso openssl gdb
```

Install [rustup](https://rustup.rs). `rust-toolchain.toml` pins the compiler and
the target. Limine is downloaded on the first build, pinned by version and
SHA-256.

Under WSL, compiling is faster with the build directory outside `/mnt`:

```sh
export CARGO_TARGET_DIR=$HOME/.cache/clos-target
```

## Commands

| Command | Result |
| --- | --- |
| `make iso` | `build/clos.iso` |
| `make run`, `make run-bios` | Boots the ISO in a window, with the log in the terminal |
| `make test` | Unit tests, then boot tests |
| `make check` | Formatting and lints, with warnings as errors |
| `make clean` | Removes everything that was built |

Equal sources produce an identical ISO. Build the kernel with `make`: it removes
local paths, which would otherwise include your user name, from the image.

## Boot tests

`tests/boot_tests.py` creates an ISO and a virtual machine for each test, runs
several at once, presses keys through QEMU's monitor and reads the serial log.
Screenshots go to `build/screenshots`.

```sh
python3 tests/boot_tests.py <kernel> build/programs --only reboot
```

They use words on the kernel command line, which are also handy by hand. The
fourth argument of `scripts/make-iso.sh` sets it:

| Word | Effect |
| --- | --- |
| `clos.keyboard=<layout>` | Layout to start with: `us`, the default of the kernel, or `latam`, the default of the Makefile |
| `clos.theme`, `clos.accent`, `clos.wallpaper` | Look to start with: the words of each command, separated by commas |
| `clos.start=<program>` | Program that opens at the start |
| `clos.test.host=<name>=<address>:<port>` | Makes a name lead to a test server. It still has to prove who it is |
| `clos.mirror` | Copies the terminal, including what is typed, to the serial log |
| `clos.test=<fault>` | Provokes a fault once the desktop is ready: `panic`, `page-fault`, `write-code`, `write-code-alias`, `execute-data`, `stack-overflow` or `invalid-opcode` |

## Programs

A program is a file in `programs/src/bin`. It uses `clos_programs` instead of the
standard library:

```rust
#![no_std]
#![no_main]

clos_programs::entry!(main);

fn main(argument: &str) -> u8 {
    clos_programs::println!("You said: {argument}");
    0
}
```

Add its name to `programs/Cargo.toml` and to `PROGRAM_NAMES` in the `Makefile`. It
can take up to 64 KiB as a file and 4 MiB in memory.

A new system call starts in `crates/clos-abi`. The compiler then asks for the
capability it needs and for its implementation in `clos-core/src/syscall.rs`. Add
what could go wrong with its arguments to `programs/src/bin/probe.rs`.

## Debugging

Start QEMU with `-s -S` added and connect GDB to it. The kernel is not
relocated, so symbols match without further setup:

```sh
gdb <kernel> -ex 'target remote :1234' -ex 'hbreak kernel_main' -ex continue
```

To find the line behind a crash screen, pass its `rip` value to
`addr2line -e <kernel>`. The serial log has the `rip` of programs that crash.

## Conventions

- Code that does not need hardware goes into `clos-core` or `clos-ui`, with tests.
- Every `unsafe` block states why it is sound.
- Commit messages follow [Conventional Commits](https://www.conventionalcommits.org), in English.
- Nothing is listed as running unless it exists and has been tested.
