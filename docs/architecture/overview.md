# Architecture

CLOS is hybrid in the sense that its kernel, interface and services are its own,
while proven components do what they already do well: Limine boots the machine,
and a few small Rust crates cover standard hardware.

```
 programs    hello, probe                                        ring 3, isolated
 ---------------------------- system calls ----------------------------
 clos-ui     renderer, themes, desktop, boot and crash screens   no unsafe code
 clos-core   shell, files, policy, page table and ELF logic      no unsafe code
 kernel      CPU, interrupts, memory, drivers, session           touches hardware
 Limine      loads the kernel and the programs
```

`clos-core` and `clos-ui` forbid `unsafe` and know nothing about hardware, so
they are tested on the development machine like any other library. Only the kernel
and the programs need QEMU to be tested.

| Path | Content |
| --- | --- |
| `boot/` | Limine configuration |
| `kernel/` | The kernel binary and its linker script |
| `programs/` | The programs, and the small library they share |
| `crates/clos-abi/` | The system calls, as both sides see them |
| `crates/clos-core/` | Logic that does not depend on hardware |
| `crates/clos-net/` | TCP/IP for the kernel |
| `crates/clos-chat/` | Encryption, HTTP and AI services for programs |
| `crates/clos-ui/` | Rendering and visual identity, with the fonts |
| `scripts/` | Limine download and ISO creation |
| `tests/` | Boot tests in QEMU |

## Boot sequence

1. The firmware, UEFI or BIOS, starts Limine from the ISO.
2. Limine loads the kernel at `0xffffffff80000000` and the programs as separate
   files, maps physical memory (the direct map), sets a graphics mode and answers
   the requests found in the `.limine_requests` section of the kernel
   (`kernel/src/boot/limine.rs`).
3. `_start` switches from Limine's stack to the kernel's own, which has a guard
   page below it (`arch/entry.rs`).
4. `kernel_main` opens the serial log, validates the boot information, and loads
   its descriptor tables, exception handlers, interrupt controller and timer.
5. The frame allocator takes the usable memory. The kernel builds its own page
   tables, switches to them and creates the heap. Then it turns on the protections
   that the CPU offers.
6. The boot screen appears while six steps run: interrupts, memory protection,
   memory allocation, firmware tables, keyboard and files. The first three are
   mandatory and stop the boot if they fail. Each step stays visible for at
   least 220 ms, so that it can be read.
7. The desktop fades in and the session starts.

## Memory

CLOS builds its page tables itself. See
[decision 5](../decisions/0005-own-page-tables.md).

| Addresses | Content | Access |
| --- | --- | --- |
| `0x400000` to `0x40000000` | Code and data of a program | Program, as its file says |
| Below `0x7ffff0000000` | Its argument and its stack of 64 KiB | Program |
| Start of the upper half, where Limine puts it | Direct map: physical memory | Kernel. Writable only where it has to be |
| From `0xffffff0000000000` | Kernel stack of the running program | Kernel |
| From `0xffffffff80000000` | Kernel image | Kernel, the least that each segment needs |

- **Frames.** A bitmap covers all physical memory. Only regions marked usable are
  handed out. The memory of the bootloader is left alone, because the boot
  information lives there. Invalid and double frees are detected.
- **Heap.** One physically contiguous block with a first-fit allocator: 16 MiB
  plus three screen buffers.
- **Address spaces.** The kernel has one with an empty lower half. Each program
  gets another one that shares the upper half, without access to it. When a
  program ends, all its memory is returned.
- **Rules.** No page is writable and executable, and only the lower half can
  belong to programs. The code that writes page tables refuses anything else, and
  every boot verifies it by walking the live tables. The kernel code has no
  writable alias in the direct map.

## Interrupts and time

Exceptions, interrupts and system calls enter through assembly stubs that save all
registers and call one Rust function. Double faults, page faults, NMIs and machine
checks have their own stacks, so a kernel stack overflow can still be reported.

The 8259 PIC delivers two interrupts: the timer, about 250 times per second, and
the keyboard. Handlers do the minimum: count a tick, or store scancodes in a
lock-free queue.

## Programs

`run` starts a program from `/programs`, where the ISO's programs show up after
every boot. The kernel checks the ELF file, copies its segments into a new address
space, and lets it run in ring 3 until something happens:

| What stops it | What the kernel does |
| --- | --- |
| Timer or keyboard | Updates the screen, looks for Ctrl+C and goes on |
| `int 0x80` | Answers the system call and goes on |
| An exception | Ends the program and explains why |

For the rest of the kernel this is a function call that returns the reason. See
[decision 6](../decisions/0006-programs-and-system-calls.md). There is one program
at a time, and the shell waits for it.

| Call | Purpose | Capability |
| --- | --- | --- |
| `exit(code)` | End | None |
| `write(address, length)` | Show text on the terminal, up to 4096 bytes | Use the terminal |
| `uptime()` | Milliseconds since boot | Read system information |
| `version(address, length)` | Copy the version into a buffer | Read system information |
| `power_off()` | Turn the machine off | Control power, which programs do not have |

`crates/clos-abi` defines the registers and the errors.

## Session

The kernel has one flow of execution. The main loop decodes the queued scancodes
with the chosen keyboard layout, including dead keys for accents, passes the keys
to the line editor and the shell, updates what changed on screen, and then sleeps
until the next interrupt.

Shell commands never touch hardware. A command that needs the kernel returns an
effect, such as running a program, and the session carries it out.

## Interface

Everything is drawn by software into an off-screen buffer. Only the areas that
changed are copied to the framebuffer. Roboto and Roboto Mono are rasterised when
the kernel is compiled, so no font code runs inside it. The logo, the background
and the icons are original and drawn by code, using integers only.

A theme is computed from two colors, a tint and an accent. Text colors are then
moved towards white or black until their contrast is at least 4.5 to 1, so any
color that the operator chooses stays readable.

The layout adapts to the screen: below 1000 pixels of width only the terminal is
shown.

## Services

The `services` command and the panel on the desktop show the real state of each
part. A service is still a module of the kernel, not a process.

| Service | State |
| --- | --- |
| Event dispatcher | Running: timer and keyboard events |
| Storage | Running: in-memory files, lost on restart |
| Permissions | Running: fixed policy and audit log |
| System information | Running |
| Offline assistant | Off by default, keywords only |
| Programs | Running: in user mode, one at a time |
| Network | Running once the machine has an address |
| Scheduler | Planned |

## Network

```
 claude, chatgpt, fetch   chat, HTTP, JSON, TLS (clos-chat)          ring 3
 ----------------------   system calls: connect, send, receive
 kernel                   permission for this server, TCP/IP (clos-net)
 virtio                   packets, in memory shared with the card
```

The network card has no interrupt. The main loop asks it for packets each time it
wakes up, about 250 times per second. Calls that take time do not block the kernel:
it keeps the request, goes on with the desktop, and tries again later.

`clos-chat` and `clos-net` have no `unsafe` code and do not know about CLOS. The first
one can also be tried on the development machine:
`cargo run -p clos-chat --example connect -- example.com`.
