# 6. Enter programs like a function, and the kernel through an interrupt

**Context.** Programs in ring 3 need a way in and a way back. The usual instruction
for system calls, `syscall`, is fast, but it does not switch stacks. The kernel has
to do that by hand while registers still belong to the program, and mistakes there
have caused serious flaws in several systems.

**Decision.** System calls use `int 0x80`. The CPU itself switches to the kernel
stack named in the TSS, exactly as for interrupts and exceptions, so one entry path
serves all three. `syscall` stays disabled.

For the kernel, running a program is a call that returns why it stopped. The session
handles the reason on its own stack and calls again. No kernel code waits in the
middle of a system call.

Programs have no floating point unit, because its state would have to be saved and
cleared for each one.

**Consequences.** Little code with privileges at the boundary. A system call costs
more than with `syscall`, which does not matter for the calls that exist. A scheduler
can choose which program to continue in the place where the session does it now.
Programs that need floating point have to wait until its state is saved.
