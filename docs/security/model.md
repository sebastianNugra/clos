# Security model

This describes what CLOS 0.1 protects, how that was checked, and what it does
not protect.

## Enforced by the CPU

| Protection | Evidence |
| --- | --- |
| Kernel code cannot be modified through its own mapping | Boot check, `fault-write-code` test |
| Kernel data, heap and stack cannot be executed | Boot check, `fault-execute-data` test |
| A kernel stack overflow stops the system instead of corrupting data | `fault-stack-overflow` test |
| Access to unmapped memory stops the system | `fault-page-fault` test |

After any unexpected fault, CLOS shows and logs the error and halts. It does not
try to continue from a state that it cannot trust.

## Enforced by code

**Permission policy** (`clos-core/src/security.rs`). A fixed table decides what
each subject may do. Whatever is not listed is denied.

| Capability | Operator | Assistant |
| --- | --- | --- |
| Read system information, read files | Allowed | Allowed |
| Change files, change preferences, control the assistant | Allowed | Denied |
| Control power | After typing `yes` | Denied |
| Change the policy, access hardware directly | Denied | Denied |

The policy is part of the code. No command, file or request can change it.

**Audit log.** File changes, confirmations, and every assistant request are
recorded with a sequence number. It cannot be edited or cleared from CLOS. It
holds the last 128 events, in memory only.

**Assistant.** It is off after every boot. A provider can only propose the use of
a tool from a fixed list. The proposal is treated as untrusted: its form is
validated, the policy is applied and the result is audited. No tool runs
commands or code. `ai lock` disables the assistant until the next restart.

**Input validation.** Sizes, depths and characters are limited in command lines,
paths, files and assistant requests. ACPI tables are read only where the memory
map says they are mapped, and their lengths and checksums are verified.

**No remote input.** The serial port is only written to, and there is no network.

## Not protected

- **There is no isolation.** Everything runs in kernel mode in one address space.
  The policy is code that checks itself, not a barrier: a memory safety bug in
  the kernel would bypass it.
- **There are no users or passwords.** Whoever is at the keyboard is the operator.
- **Kernel code has a second, writable mapping** in the direct map. That mapping
  is not executable, but it could be used to modify code.
- **There is no address randomisation.** The kernel is always loaded at the same
  address.
- **Secure Boot is not supported**, and the ISO is not signed.
- **The kernel command line is trusted.** Whoever can edit the boot entry can
  provoke test faults or copy the terminal to the serial port.
- **Cancelling an assistant request** is implemented and unit tested, but cannot
  be triggered from the keyboard, because the offline provider answers at once.

There are no keys or credentials in the kernel, the ISO or the repository.
