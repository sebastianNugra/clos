# Architecture

CLOS is hybrid in the sense that its kernel, interface and services are its own,
while proven components do what they already do well: Limine boots the machine,
and a few small Rust crates cover standard hardware.

```
 clos-ui     renderer, themes, desktop, boot and crash screens   no unsafe code
 clos-core   shell, files, policy, assistant, allocator logic    no unsafe code
 kernel      CPU, interrupts, memory, drivers, session           touches hardware
 Limine      loads the kernel and describes the machine
```

`clos-core` and `clos-ui` forbid `unsafe` and know nothing about hardware, so
they are tested on the development machine like any other library. The kernel is
the only crate that needs QEMU to be tested.

| Path | Content |
| --- | --- |
| `boot/` | Limine configuration |
| `kernel/` | The kernel binary and its linker script |
| `crates/clos-core/` | Logic that does not depend on hardware |
| `crates/clos-ui/` | Rendering and visual identity, with the fonts |
| `scripts/` | Limine download and ISO creation |
| `tests/` | Boot tests in QEMU |

## Boot sequence

1. The firmware, UEFI or BIOS, starts Limine from the ISO.
2. Limine loads the kernel at `0xffffffff80000000`, maps physical memory (the
   direct map), sets a graphics mode and answers the requests found in the
   `.limine_requests` section of the kernel (`kernel/src/boot/limine.rs`).
3. `_start` switches from Limine's stack to the kernel's own, which has a guard
   page below it (`arch/entry.rs`).
4. `kernel_main` opens the serial log, validates the boot information, and loads
   its descriptor tables, exception handlers, interrupt controller and timer.
5. The frame allocator takes the usable memory, the page tables are hardened and
   the heap is created.
6. The boot screen appears while six steps run: interrupts, memory protection,
   memory allocation, firmware tables, keyboard and files. The first three are
   mandatory and stop the boot if they fail. Each step stays visible for at
   least 220 ms, so that it can be read.
7. The desktop fades in and the session starts.

## Memory

CLOS keeps the address space that Limine builds and tightens it. See
[decision 2](../decisions/0002-inherited-address-space.md).

- **Frames.** A bitmap covers all physical memory. Only regions marked usable are
  handed out. Memory that belongs to the bootloader is left alone, because the
  page tables and the boot information live there. Invalid and double frees are
  detected.
- **Heap.** One physically contiguous block with a first-fit allocator: 16 MiB
  plus three screen buffers.
- **Permissions.** Each segment of the kernel image gets the narrowest rights.
  The direct map is made non-executable. Every boot verifies this by walking the
  live page tables.

There is a single address space. CLOS has no virtual memory management beyond
this and no isolation between components.

## Interrupts and time

Exceptions and interrupts enter through assembly stubs that save all registers
and call one Rust function. Double faults, page faults, NMIs and machine checks
have their own stacks, so a kernel stack overflow can still be reported.

The 8259 PIC delivers two interrupts: the timer, about 250 times per second, and
the keyboard. Handlers do the minimum: count a tick, or store scancodes in a
lock-free queue.

## Session

There is one flow of execution. The main loop decodes the queued scancodes with
the chosen keyboard layout, including dead keys for accents, passes the keys to the line editor and the shell, updates what changed on screen, and then
sleeps until the next interrupt.

Shell commands never touch hardware. A command that needs the kernel returns an
effect, such as turning the machine off, and the session carries it out.

## Interface

Everything is drawn by software into an off-screen buffer. Only the areas that
changed are copied to the framebuffer. Roboto and Roboto Mono are rasterised when
the kernel is compiled, so no font code runs inside it. The logo, the background
and the icons are original and drawn by code, using integers only.

The layout adapts to the screen: below 1000 pixels of width only the terminal is
shown.

## Services

The `services` command and the panel on the desktop show the real state of each
part. In version 0.1 a service is a module of the kernel, not a process.

| Service | State |
| --- | --- |
| Event dispatcher | Running: timer and keyboard events |
| Storage | Running: in-memory files, lost on restart |
| Permissions | Running: fixed policy and audit log |
| System information | Running |
| Assistant interface | Off by default, offline keywords only |
| Process manager, application registry, network | Planned |
