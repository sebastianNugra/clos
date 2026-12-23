# Roadmap

None of this exists yet. The order matters: each step needs the one before it.

## 1. Several programs

Version 0.2 runs one isolated program at a time. The next step is a scheduler that
switches between several, which needs the APIC timer in place of the PIC, a saved
floating point state, and system calls to read files and keys. Then the shell can
move out of the kernel, and the desktop after it.

## 2. Permanent storage

A virtio-blk driver over PCI, then a filesystem behind the existing `FileSystem`
trait: FAT32 for exchange with other systems, or a simple journaled format. It
will count as permanent once a test writes a file, restarts and reads it back.

## 3. Better chats

The chats work, but they forget everything on restart, and keys come from the host.
Permanent storage would change both. After that: letting Claude use tools, each one
with a permission of its own and the confirmation of the operator. OpenAI offers to
sign in with a ChatGPT account to open source programs, which needs a browser or a
second device.

## 4. Real network cards

CLOS only knows the virtual card of QEMU. An e1000 driver would add VirtualBox,
VMware and some physical machines. IPv6 is missing as well.

## Smaller improvements

- More keyboard layouts, starting with the one of Spain
- Mouse and USB keyboard
- Tests on physical hardware
- Kernel address randomisation
- User accounts, windows and applications, once there are processes
