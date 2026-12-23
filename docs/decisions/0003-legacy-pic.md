# 3. Use the legacy PIC and turn the local APIC off

**Context.** Since base revision 5, Limine hands over with the local APIC enabled
and its LINT0 input masked. In that state, interrupts from the 8259 PIC never
reach the CPU. CLOS needs two interrupts, the timer and the keyboard, on one CPU.

**Decision.** Disable the local APIC through its base register and use the PIC.
The register is written without asking CPUID first: CPUID stops reporting an APIC
that has been disabled, and in QEMU it stays that way after a restart, although
the APIC is enabled again. Trusting it left the restarted system without a timer.
The `reboot` test covers this.

**Consequences.** Simple, and enough for version 0.1. More than one CPU, or
devices with message-signalled interrupts, will need the APIC.
