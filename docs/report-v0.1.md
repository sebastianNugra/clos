# Engineering report: CLOS 0.1

23 December 2026. All results come from a build in a fresh clone of this
repository. "Verified" always means verified in QEMU, never on physical hardware.

## 1. Summary

CLOS 0.1 is a bootable operating system with its own Rust kernel. It starts from
its ISO with UEFI or BIOS, shows a graphical desktop and accepts commands from the
keyboard. No Linux component runs in it.

## 2. Architecture

Limine loads a kernel made of a hardware layer and two hardware-independent
libraries. See the [architecture overview](architecture/overview.md).

## 3. Technologies and dependencies

Rust 1.100.1 stable (`no_std`), Limine 12.12.0, nine crates in the kernel, Roboto
and Roboto Mono. Versions and licenses are in
[THIRD_PARTY.md](../THIRD_PARTY.md). Tested with Ubuntu 26.04 under WSL2,
QEMU 10.2 and OVMF 2025.11.

## 4. Repository structure

See the table in the [architecture overview](architecture/overview.md).

## 5. Build

```sh
sudo apt-get install gcc make curl python3 qemu-system-x86 ovmf xorriso
make iso
```

## 6. Run

```sh
make run
```

Or directly, once the ISO exists:

```sh
qemu-system-x86_64 -machine q35 -m 512M -cdrom build/clos.iso
```

## 7. Evidence

| Validation asked for by the specification | Result |
| --- | --- |
| Cargo build succeeds | Yes, with lints and warnings as errors |
| Kernel binary is generated | Yes, static x86_64 ELF |
| Boot files and ISO are generated | Yes, with BIOS and UEFI boot entries |
| QEMU recognises the ISO and boots the kernel | Yes, with UEFI and BIOS |
| Startup output is visible | Yes, on screen and serial port |
| Framebuffer | Yes, 1280×800 and 800×600 |
| Keyboard | Yes, with key presses sent by QEMU |
| Shell commands | Yes, their output is checked |
| Panics do not fail silently | Yes, six provoked faults are reported on screen and serial port |

99 of 99 unit tests and 20 of 20 boot tests pass. The boot tests cover commands,
editing, keyboard layouts, shutdown, restart, clock accuracy, a machine without keyboard, without
display, with little and too little memory, with memory above 4 GiB, and faults.

| Boot | Crash screen |
| --- | --- |
| ![Boot screen](images/boot.png) | ![Stack overflow report](images/fault-stack-overflow.png) |

| Dark theme | Light theme |
| --- | --- |
| ![Dark desktop](images/desktop-dark.png) | ![Light desktop](images/desktop-light.png) |

Two problems found this way are worth remembering. After a restart the timer did
not run ([decision 3](decisions/0003-legacy-pic.md)), and the kernel image
contained the path of the developer's home folder, which the build now prevents.

## 8. Implemented

Boot, serial log, exceptions, interrupts, timer, frame allocator, heap, memory
protection for the kernel, PS/2 keyboard with US and Latin American layouts, ACPI
shutdown and restart, renderer, desktop with two themes, boot and crash screens,
shell with 25 commands, in-memory files, permission policy and audit log.

## 9. Partially implemented

- **Assistant.** The interface, its checks and its emergency stop work. The
  provider only matches keywords. Cancellation has no way to be triggered by hand.
- **VFS.** There is one filesystem, always mounted at the root.
- **Services.** They are modules of the kernel, not separate processes.

## 10. Not implemented

User mode, processes, multitasking, IPC, permanent storage, network, sound, mouse,
USB, several CPUs, user accounts, movable windows, applications and a real AI
provider.

## 11. Known limitations

- There are two keyboard layouts, US and Latin American. The choice made with the
  `keyboard` command is lost on restart.
- The clock shows UTC, taken from the machine's clock at boot.
- The display needs 32 bits per pixel. Without a usable one, CLOS boots and logs,
  but offers no session.
- Machines that need a USB keyboard only work if their firmware emulates PS/2.
- Shutdown finds the usual form of the ACPI `_S5` object without interpreting
  ACPI bytecode. Where that fails, CLOS asks to turn the machine off by hand.

No open bugs are known.

## 12. Security limitations

The main one is that nothing is isolated: everything runs in kernel mode. The full
list is in the [security model](security/model.md#not-protected).

## 13. Resource usage

Measured in QEMU without hardware acceleration, on a Ryzen 7 1700, with 512 MiB
of memory and a screen of 1280×800.

| Measurement | Value |
| --- | --- |
| ISO | 5.8 MiB, mostly Limine |
| Kernel code and constants | 334 KiB |
| Physical memory in use at the desktop | 27 MiB, reserved for the heap |
| Heap in use at the desktop | 7.8 MiB, mostly screen buffers |
| Kernel start to desktop | 1.9 s, of which 1.3 s are the visible boot steps |
| Power-on to desktop | 5.4 s with UEFI, 2.5 s with BIOS |
| Processor use of QEMU while idle | 3 % of one core |

## 14. Repository

<https://github.com/sebastianNugra/clos>

## 15. Next milestone

User mode: page tables managed by CLOS, system calls and a first isolated program.
The [roadmap](roadmap.md) explains why it comes first.
