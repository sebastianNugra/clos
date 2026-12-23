# 2. Keep the bootloader's address space

**Status.** Replaced by [decision 5](0005-own-page-tables.md) in version 0.2.

**Context.** Limine leaves working page tables: the kernel with the permissions of
each segment, and physical memory in a direct map that is writable and
executable.

**Decision.** CLOS keeps those tables instead of building its own. It makes the
direct map non-executable, unmaps the page below the kernel stack and checks the
result on every boot.

**Consequences.** Memory protection for the kernel with little code. The memory of
the bootloader, about 40 MiB with UEFI, cannot be reused. Kernel code also stays
reachable through the direct map, which is writable. User mode will need page
tables managed by CLOS, and that will replace this decision.
