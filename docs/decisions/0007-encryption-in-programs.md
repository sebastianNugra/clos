# 7. TCP/IP in the kernel, encryption in programs

**Context.** Talking to an AI service needs a network driver, TCP/IP, TLS, HTTP and
JSON. All of it handles data from strangers. CLOS runs one program at a time, so a
network service of its own in user mode is not possible yet.

**Decision.** The kernel contains the driver and TCP/IP, with `virtio-drivers` and
`smoltcp`. TLS, HTTP and JSON run inside each program, with `rustls`. Programs ask for
a connection by name, and the kernel decides whether they may have it.

`rustls` gets its algorithms from `rustls-rustcrypto`. The usual choices, `ring` and
`aws-lc-rs`, need vector instructions or an operating system.

**Consequences.** The largest and most exposed part has no privileges, and the kernel
never sees the content of a connection. In exchange, each network program is about
1 MB large, and the cryptography is a pre-release that nobody has audited. When there
is a scheduler, TCP/IP can move out of the kernel too.
