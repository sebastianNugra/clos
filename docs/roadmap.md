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

## 3. Network

| Layer | Plan |
| --- | --- |
| Bus | PCI enumeration, shared with storage |
| Driver | virtio-net first, as QEMU provides it. e1000 later, for real hardware |
| Protocols | [smoltcp](https://github.com/smoltcp-rs/smoltcp) for ARP, IP, UDP, TCP, DHCP and DNS |
| Encryption | TLS in user mode, which needs a source of randomness and trusted time |
| Interface | Sockets as system calls, behind a new network capability in the policy |

## 4. A real assistant

The path that requests take already exists: provider, proposal, validation,
policy, audit and emergency stop. A real provider would add:

- a separate process without access to files, devices or the policy;
- network access limited to the provider's address;
- credentials given by the user at run time, never stored in the kernel or ISO;
- confirmation by the user for anything that changes the system.

CLOS will keep working without an assistant, a key or a connection.

## Smaller improvements

- More keyboard layouts, starting with the one of Spain
- Mouse and USB keyboard
- Tests on physical hardware
- Kernel address randomisation
- User accounts, windows and applications, once there are processes
