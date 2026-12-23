# Development guide

## Setup

Linux, or Ubuntu under WSL. Tested with Ubuntu 26.04, QEMU 10.2 and Rust 1.100.1.

```sh
sudo apt-get install gcc make curl python3 qemu-system-x86 ovmf xorriso gdb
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
python3 tests/boot_tests.py <kernel> --only reboot
```

They use words on the kernel command line, which are also handy by hand. The
third argument of `scripts/make-iso.sh` sets it:

| Word | Effect |
| --- | --- |
| `clos.keyboard=<layout>` | Layout to start with: `us`, the default of the kernel, or `latam`, the default of the Makefile |
| `clos.mirror` | Copies the terminal, including what is typed, to the serial log |
| `clos.test=<fault>` | Provokes a fault once the desktop is ready: `panic`, `page-fault`, `write-code`, `execute-data`, `stack-overflow` or `invalid-opcode` |

## Debugging

Start QEMU with `-s -S` added and connect GDB to it. The kernel is not
relocated, so symbols match without further setup:

```sh
gdb <kernel> -ex 'target remote :1234' -ex 'hbreak kernel_main' -ex continue
```

To find the line behind a crash screen, pass its `rip` value to
`addr2line -e <kernel>`.

## Conventions

- Code that does not need hardware goes into `clos-core` or `clos-ui`, with tests.
- Every `unsafe` block states why it is sound.
- Commit messages follow [Conventional Commits](https://www.conventionalcommits.org), in English.
- Nothing is listed as running unless it exists and has been tested.
