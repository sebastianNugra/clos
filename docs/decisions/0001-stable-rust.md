# 1. Stable Rust and our own Limine bindings

**Context.** The `limine` crate (0.6.5) enables an unstable compiler feature, so it
only builds with nightly Rust. The `x86-interrupt` calling convention, common in
Rust kernels, also needs nightly.

**Decision.** CLOS uses a pinned stable compiler. It declares the eight requests of
the Limine protocol that it needs, following the official specification for base
revision 6, and enters interrupts through assembly stubs.

**Consequences.** Builds are reproducible and do not depend on nightly changes. In
exchange, about 300 lines of bindings and 100 of assembly stubs are ours to maintain.
