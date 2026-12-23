# Roadmap

None of this exists yet. The order matters: each step needs the one before it.

## 1. User mode

Page tables managed by CLOS, system calls, a scheduler and an ELF loader. This is
the recommended next milestone, because every other promise about security or
applications depends on it. The shell would be the first program to move out of
the kernel. It needs the APIC timer in place of the PIC.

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

- More keyboard layouts, starting with Spanish and Latin American
- Mouse and USB keyboard
- Tests on physical hardware
- Kernel address randomisation
- User accounts, windows and applications, once there are processes
