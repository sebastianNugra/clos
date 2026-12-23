# 5. Build the page tables in the kernel

**Context.** Isolated programs need an address space each. The tables of the
bootloader have one, map all memory as writable and executable in the direct map,
and live in memory that the kernel does not manage.

**Decision.** CLOS builds its own tables at boot. The logic is in `clos-core`,
without `unsafe` code, and works on any memory that holds tables, so unit tests run
it on a plain vector. It refuses pages that break the rules: writable and executable
at once, or for programs outside the lower half.

The direct map keeps the address that Limine chose, because the boot information
contains pointers into it. It is writable only for usable memory and the
framebuffer. The kernel's half is shared by all address spaces, and the tables for
anything added to it later exist from the start.

**Consequences.** Replaces [decision 2](0002-inherited-address-space.md). A program
cannot name memory of others, and the writable alias of the kernel code is gone. The
memory of the bootloader, about 40 MiB with UEFI, is still not reused. There is no
paging to disk, no copy on write and no memory that grows on demand.
