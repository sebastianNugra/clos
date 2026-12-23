# 4. The shell runs inside the kernel

**Context.** A shell in user mode needs processes, system calls and page tables of
its own.

**Decision.** In version 0.1 the shell is part of the kernel. It lives in
`clos-core`, without access to hardware or `unsafe` code, and asks the kernel for
anything else by returning an effect.

**Consequences.** There is no protection by the CPU between the shell and the
kernel. The narrow interface between them, the `System` trait and the `Effect`
type, is where system calls can go later. Version 0.2 has processes and system
calls, but the shell needs more of them, for files and keys, before it can move.
