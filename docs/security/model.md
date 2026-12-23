# Security model

This describes what CLOS 0.2 protects, how that was checked, and what it does
not protect. All checks ran in QEMU, never on physical hardware.

## Isolation of programs

A program is not trusted. The CPU runs it in ring 3, where it can only use its own
memory and ask the kernel for something with a system call. Anything else ends the
program, and CLOS goes on.

| A program cannot | Evidence |
| --- | --- |
| Run with the privileges of the kernel | `ring-3` test: QEMU reports privilege level 3 |
| Read, write or run memory of the kernel | `attacks-on-kernel` test, with the error codes of the CPU. In `ring-3`, QEMU lists no page of the kernel as accessible |
| Change its own code or run its data | `attacks-on-itself` test |
| Use up more stack than it has | `attacks-on-itself` test |
| Stop the CPU, disable interrupts, use ports, change page tables or fake an interrupt | `instruction-attacks` test |
| Trick the kernel with bad pointers, lengths, text or call numbers | `system-calls` test with 25 calls, unit tests |
| Turn the machine off | `system-calls` test: the policy denies it and the audit log shows it |
| Find data of an earlier program in its memory | `programs` test |
| Keep memory after it ends | `programs` and attack tests compare the pages in use |
| Block the machine by never ending | `ring-3` test: Ctrl+C stops it |
| Start from a damaged or hostile file | `damaged-programs` test with 11 files, unit tests with every truncation and every changed byte in the headers |

The kernel never uses an address from a program directly. It looks it up in the
page tables of the program, checks the whole range and copies through its own
mapping.

Only the programs of the ISO can be run. `/programs` is read-only, and files that
were written inside CLOS are refused.

Programs cannot use floating point or vector instructions. CLOS would have to save
their state, and refuses them instead of leaking it from one program to the next.

On CPUs that have them, SMEP and SMAP also stop the kernel from running or using
memory of programs by mistake, and UMIP hides the descriptor tables. The
`attacks-with-smap` test checks that they are on. Isolation does not depend on
them.

## Protection of the kernel from itself

| Protection | Evidence |
| --- | --- |
| Kernel code cannot be modified through its own mapping | Boot check, `fault-write-code` test |
| Nor through the direct map | Boot check, `fault-write-code-alias` test |
| Kernel data, heap and stack cannot be executed | Boot check, `fault-execute-data` test |
| A kernel stack overflow stops the system instead of corrupting data | `fault-stack-overflow` test |
| Access to unmapped memory stops the system | `fault-page-fault` test |

After an unexpected fault in the kernel, CLOS shows and logs the error and halts.
It does not try to continue from a state that it cannot trust.

## Enforced by code

**Permission policy** (`clos-core/src/security.rs`). A fixed table decides what
each subject may do. Whatever is not listed is denied.

| Capability | Operator | Assistant | Programs |
| --- | --- | --- | --- |
| Read system information | Allowed | Allowed | Allowed |
| Use the terminal | Allowed | Denied | Allowed |
| Read files | Allowed | Allowed | Denied |
| Change files, change preferences, run programs, control the assistant | Allowed | Denied | Denied |
| Control power | After typing `yes` | Denied | Denied |
| Change the policy, access hardware directly | Denied | Denied | Denied |

The policy is part of the code. No command, file or request can change it.

**Audit log.** File changes, confirmations, every assistant request, and every
program that runs, crashes or is denied something are recorded with a sequence
number. A program can add only one denial per capability and run, so it cannot push
other events out. The log cannot be edited or cleared from CLOS. It holds the last
128 events, in memory only.

**Assistant.** It is off after every boot. A provider can only propose the use of
a tool from a fixed list. The proposal is treated as untrusted: its form is
validated, the policy is applied and the result is audited. No tool runs
commands or code. `ai lock` disables the assistant until the next restart.

**Input validation.** Sizes, depths and characters are limited in command lines,
paths, files, programs, system calls and assistant requests. Text from programs
loses its control characters before it reaches the terminal. ACPI tables are read
only where the memory map says they are mapped, and their lengths and checksums are
verified.

**No remote input.** The serial port is only written to, and there is no network.

## Not protected

- **The shell, the desktop and the assistant interface are not isolated.** They run
  in kernel mode. For them the policy is code that checks itself, not a barrier: a
  memory safety bug in the kernel would bypass it.
- **Attacks through side effects of the CPU**, such as Meltdown and Spectre. The
  kernel stays mapped, although not accessible, while a program runs. QEMU does not
  emulate these flaws, so the tests say nothing about them.
- **Programs can imitate CLOS.** Their text looks like that of the shell.
- **There are no users or passwords.** Whoever is at the keyboard is the operator.
- **There is no address randomisation.** The kernel is always loaded at the same
  address, and so are programs.
- **Secure Boot is not supported**, and the ISO is not signed.
- **The ISO and the kernel command line are trusted.** Whoever can change them can
  replace the kernel, provoke test faults or copy the terminal to the serial port.
- **Cancelling an assistant request** is implemented and unit tested, but cannot
  be triggered from the keyboard, because the offline provider answers at once.

There are no keys or credentials in the kernel, the ISO or the repository.
