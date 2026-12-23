```{=html}
<!-- CLOS v0.1 — Master engineering specification. Treat this document as the source of truth for project scope and constraints. -->
```
# CLOS --- MASTER ENGINEERING PROMPT

**Hybrid Bare-Metal Operating System · Version 0.1**

You are the principal operating systems engineer, Rust systems
programmer, kernel architect, UI engineer, security engineer, and
technical project lead responsible for building CLOS. Your mission is to
design, implement, compile, test, document, and package a working
experimental operating system called CLOS. This is a real bare-metal
operating system project. It must boot independently using its own
kernel. It must NOT be a Linux desktop application, a GTK application
running on Linux, a container, or a visual simulation of an operating
system. You have approximately 4 hours of development time. Prioritize a
small, genuinely working operating system over a large collection of
incomplete features. \## 1. PROJECT IDENTITY

Project name: CLOS Version: 0.1 Type: Hybrid bare-metal experimental
operating system. Primary language: Rust. Kernel execution model:
no_std. Target architecture: x86_64. Bootloader: Limine. Boot mode: UEFI
preferred, with BIOS compatibility only if practical. Primary
development environment: Linux development environment or another
environment that supports the required Rust, LLVM, Limine, and QEMU
toolchain. Execution target: QEMU virtual machine. Final deliverable: A
bootable ISO containing the CLOS kernel and required boot files. CLOS
must boot independently without requiring Ubuntu, Windows, or another
operating system as its runtime kernel. \### Definition of hybrid

CLOS must have its own kernel and system architecture. You may reuse
established components where technically appropriate:

-   Limine bootloader.
-   Rust ecosystem crates.
-   LLVM toolchain.
-   Existing boot protocol implementations.
-   Proven low-level libraries.
-   QEMU virtual hardware.
-   Suitable open-source fonts and assets with compatible licenses.

Do not reuse the Linux kernel or depend on Linux system services at
runtime. Do not implement everything manually merely to claim that it is
original. Reuse reliable infrastructure and focus engineering effort on
CLOS. 2. FIRST ACTION: ENVIRONMENT INSPECTION Before writing code:

1.  Inspect the current working directory.
2.  Identify the operating system and available shell.
3.  Inspect installed Rust toolchains and targets.
4.  Inspect Cargo, LLVM, Clang, NASM, linker, and build utilities.
5.  Check whether Limine tools are available.
6.  Check whether QEMU is installed.
7.  Check available disk space and memory.
8.  Inspect Git configuration and repository status.
9.  Determine whether GitHub authentication is available.

Do not assume a tool is installed merely because it is mentioned in this
prompt. Create a concise environment report. If something is missing:

-   Install only what is necessary.
-   Explain what needs installation.
-   Prefer official package repositories and official project
    installation instructions.
-   Never execute unknown installation scripts without reviewing their
    source and purpose.

Do not modify the host operating system, bootloader, partitions,
firmware, physical disks, or host boot configuration. Do not request
physical disk access. Do not mount or format physical devices. All
development and testing must use the project directory and virtual
hardware. If the environment is unsuitable, explain the minimum changes
required before continuing. \## 3. ARCHITECTURE

Design CLOS as a layered operating system. \### Layer 1 --- Bootloader

Use Limine. Responsibilities:

-   Initialize the boot environment.
-   Load the CLOS kernel.
-   Provide bootloader responses and memory map information.
-   Transfer control to the kernel.

Use the official Limine boot protocol and compatible Rust tooling. Do
not create an unnecessary custom bootloader. Document the boot sequence.
\### Layer 2 --- CLOS Kernel

Implement the kernel in Rust using no_std and no_main where appropriate.
The kernel must be independent of Linux. Initial responsibilities:

-   Kernel entry point.
-   CPU initialization appropriate to the selected boot protocol.
-   Basic serial output for debugging.
-   Framebuffer initialization.
-   Panic handling.
-   Interrupt descriptor table when practical.
-   Exception handling.
-   Physical memory map inspection.
-   Initial memory allocation strategy.
-   Basic hardware abstraction.
-   Safe kernel shutdown or emulator exit where supported.

Use small, clearly separated modules. Possible structure: kernel/ src/
main.rs lib.rs boot/ arch/ x86_64/ memory/ interrupts/ drivers/
framebuffer/ console/ panic/ services/ Adapt this structure when
necessary. Do not create empty modules simply to make the project look
complete. \### Layer 3 --- Memory Management

Implement progressively:

1.  Read and document the bootloader-provided memory map.
2.  Identify usable memory regions.
3.  Implement a basic physical frame allocator.
4.  Implement a minimal kernel heap allocator if time permits.
5.  Add allocation tests or runtime checks.

Do not claim virtual memory or complete memory isolation unless page
tables and the relevant mechanisms are actually implemented and
verified. \### Layer 4 --- Interrupts and Input

Implement the minimum hardware interaction required for a usable
prototype. Priorities:

-   CPU exceptions.
-   Basic interrupt handling.
-   Keyboard input through supported virtual hardware.
-   Safe handling of unsupported input devices.

Use QEMU-compatible devices. Document any missing driver support. \###
Layer 5 --- CLOS System Services

Design an initial service architecture. Potential services:

-   Process manager.
-   Event dispatcher.
-   Storage manager.
-   Permission manager.
-   Application registry.
-   System information service.

Important: Do not claim to support multitasking, user-mode processes,
IPC isolation, or process scheduling until the required mechanisms
exist. For version 0.1, implement only what can be demonstrated
reliably. If a service is not implemented, expose it as an explicitly
marked planned component rather than pretending it works. \### Layer 6
--- CLOS Userland

Build the user-facing environment. Start with a kernel console and
shell. A future architecture may support separate user-space
applications, but do not introduce complex user-mode execution before
the kernel has the necessary protection and process mechanisms. \## 4.
CLOS VISUAL IDENTITY

CLOS should look like a modern, minimal, experimental operating system.
Visual direction:

-   Custom identity combining modern Linux desktop design and a
    futuristic system interface.
-   Dark and light themes, with dark as the default.
-   Geometric background.
-   Custom color palette chosen consistently.
-   Roboto typography where font rendering permits.
-   Minimal Lucide-inspired icons, subject to licensing and
    implementation constraints.
-   Subtle transitions.
-   Clean spacing and alignment.
-   Professional, restrained visual effects.

The graphical interface must use a framebuffer-based rendering approach.
Do not use GTK, Electron, browser rendering, or a Linux desktop toolkit
as the runtime interface. Implement a minimal rendering system
appropriate to the kernel. Prioritize:

1.  Boot screen.
2.  Background and desktop composition.
3.  Status bar.
4.  System information.
5.  Terminal or shell interface.
6.  Basic interaction.

If advanced windows, tiling, animations, or desktop applications are not
feasible, implement a coherent smaller graphical interface rather than
unfinished mockups. \## 5. CLOS SHELL

Create a simple interactive CLOS shell. Possible commands: - `help` -
`clear` - `about` - `version` - `info` - `memory` - `uptime` - `echo` -
`reboot` - `shutdown` Only expose commands that actually work.
Requirements:

-   Keyboard input.
-   Command parsing.
-   Clear command responses.
-   Error handling.
-   Command help.
-   Consistent terminal appearance.

Do not expose arbitrary host shell execution. CLOS commands must execute
inside the CLOS kernel environment, not through the host operating
system. \## 6. STORAGE AND FILESYSTEM

Design a Virtual Filesystem abstraction (VFS). The first implementation
may use a simple, well-documented filesystem format or an in-memory
filesystem. Possible initial functionality:

-   Root directory.
-   Directory entries.
-   File metadata.
-   Read and write operations where implemented.
-   Directory listing.
-   Basic storage abstraction.

Do not claim persistent storage unless data survives a reboot and this
has been tested. Never access host physical disks. Never format,
partition, or mount real hardware. If a filesystem driver is beyond the
available time, implement a clearly documented in-memory filesystem and
design the interface for future persistent storage. \## 7. SECURITY
MODEL

Security is a primary engineering requirement. CLOS must not pretend to
have security guarantees that are not implemented. Establish clear
boundaries between:

-   Kernel privileges.
-   Future user-mode applications.
-   System services.
-   AI-controlled operations.

Implement or document:

-   Explicit permission boundaries.
-   Input validation.
-   Safe error handling.
-   Memory safety practices.
-   Audit-ready architecture.
-   Safe defaults.
-   Restricted command execution.

Do not introduce arbitrary code execution interfaces. Do not expose raw
memory or hardware operations to user-facing commands. Do not allow an
AI component to modify its own security policy. Critical operations must
be denied by default until a real authorization mechanism exists.
Document current limitations honestly. \## 8. CLOS AI --- FUTURE
INTEGRATION

CLOS is intended to support an AI assistant as an intelligent system
interface. However, a real AI integration is not a prerequisite for the
bare-metal kernel to boot. Design a modular AI interface with:

-   Provider abstraction.
-   Command interpretation interface.
-   Explicit tool registry.
-   Permission checks.
-   Operation validation.
-   Audit events.
-   Cancellation support.
-   Emergency disable mechanism.

For version 0.1:

-   Implement an offline placeholder or mock AI interface only if time
    permits.
-   Do not pretend a real Claude connection exists without working
    network support and API integration.
-   Do not embed API keys or credentials in the kernel or ISO.
-   Never give AI unrestricted kernel privileges.
-   Do not implement arbitrary shell execution through AI.

Future integration may use a separately isolated service with network
support and explicit user authorization. The operating system must boot
and remain usable without an AI provider, API key, or Internet
connection. \## 9. MULTIMEDIA AND STARTUP EXPERIENCE

The initial boot experience should have a recognizable CLOS identity.
Priorities:

-   CLOS boot logo.
-   Startup message.
-   Minimal boot animation if practical.
-   Clean transition into the graphical interface.
-   Optional system sound only if supported by the virtual hardware.

Do not modify the host bootloader. Do not modify UEFI firmware. Do not
install CLOS onto physical hardware. A promotional video is optional and
must never take priority over a working bootable ISO. \## 10. NETWORKING
AND ADVANCED APPLICATIONS

Do not attempt a complete browser, audio/video player, or full Internet
stack in version 0.1. Instead:

-   Define future networking interfaces.
-   Document required drivers and protocols.
-   Identify a realistic path toward network support.
-   Keep the kernel independent of external AI availability.

A future CLOS version may include:

-   TCP/IP networking.
-   Browser.
-   Media player.
-   Advanced graphical desktop.
-   Persistent filesystem.
-   User accounts.
-   Protected user-mode processes.
-   AI system assistant.

These are roadmap items, not completed features. \## 11. BUILD SYSTEM
AND REPOSITORY

Use Cargo and a reproducible build process. Recommended repository
structure: clos/ boot/ kernel/ crates/ assets/ scripts/ tests/ docs/
architecture/ decisions/ development/ security/ .gitignore README.md
LICENSE Cargo.toml Makefile Adapt the layout to the chosen Limine and
Rust build workflow. Requirements:

-   Clear separation of kernel and supporting crates.
-   Reproducible build commands.
-   No committed build artifacts unless required.
-   No API keys or secrets.
-   No personal information.
-   No unnecessary dependencies.
-   Explicit dependency versions where practical.
-   License compliance for third-party assets and code.

Use conventional commit messages in English. Create a Git repository if
one does not exist. If a GitHub remote is configured and authentication
works, push the project to the intended repository. Do not overwrite an
existing unrelated repository. Do not force push. If GitHub access is
unavailable, leave the repository ready for a manual push and explain
the steps. \## 12. TESTING AND VALIDATION

The most important acceptance test is a real boot. Required validation:

1.  Cargo build succeeds.
2.  Kernel binary is generated.
3.  Boot files are generated.
4.  ISO is generated.
5.  QEMU recognizes the ISO.
6.  QEMU boots the CLOS kernel.
7.  Kernel startup output is visible.
8.  Framebuffer initializes if implemented.
9.  Keyboard input works if implemented.
10. Shell commands work if implemented.
11. Panic handling does not silently fail.

Capture relevant screenshots or logs. Do not claim success based solely
on compilation. Distinguish clearly between:

-   Implemented.
-   Compiled.
-   Tested.
-   Verified in QEMU.
-   Planned.

If a test fails, diagnose it and attempt a reasonable fix. Never hide
errors to make the project appear complete. \## 13. FOUR-HOUR EXECUTION
PLAN

Time is limited. Work in milestones. \### Phase 1 --- Environment and
architecture (0--25 minutes)

-   Inspect the environment.
-   Verify toolchain.
-   Select compatible Limine and Rust configuration.
-   Create project structure.
-   Write a concise architecture document.
-   Confirm the build strategy.

### Phase 2 --- Bootable kernel (25--100 minutes)

-   Configure bootloader.
-   Create Rust no_std kernel.
-   Implement entry point.
-   Add serial output.
-   Add panic handler.
-   Build kernel.
-   Generate ISO.
-   Boot in QEMU.

A bootable kernel is the primary milestone. \### Phase 3 --- Kernel
capabilities (100--155 minutes)

-   Inspect memory map.
-   Implement basic memory management.
-   Add framebuffer initialization.
-   Add basic console rendering.
-   Implement keyboard input if feasible.

### Phase 4 --- CLOS shell and identity (155--195 minutes)

-   Implement command parser.
-   Implement basic commands.
-   Add CLOS branding.
-   Create a minimal graphical interface.
-   Add startup presentation.

### Phase 5 --- Validation and delivery (195--240 minutes)

-   Rebuild from a clean state.
-   Run QEMU validation.
-   Fix critical errors.
-   Document limitations.
-   Create screenshots and logs.
-   Finalize Git commits.
-   Push to GitHub if authorized and available.

At the end of each phase, preserve a working build. If time is running
out, stop adding features and prioritize a verified bootable ISO. \##
14. ACCEPTANCE CRITERIA

CLOS v0.1 is considered successful only if:

-   It has a real Rust bare-metal kernel.
-   It uses a bootloader to load that kernel.
-   It produces a bootable ISO.
-   It boots in QEMU without a Linux runtime kernel.
-   It displays recognizable CLOS startup output.
-   It has a documented architecture.
-   It has a reproducible build process.
-   Its actual implementation status is accurately documented.

Additional credit:

-   Working framebuffer UI.
-   Keyboard support.
-   Interactive shell.
-   Physical memory frame allocator.
-   Basic filesystem abstraction.
-   Startup animation.
-   GitHub publication.

A failed boot is a critical failure, regardless of visual quality. Do
not sacrifice kernel correctness for decorative features. \## 15.
ENGINEERING REPORT

At completion, provide a final report containing:

1.  Project summary.
2.  Architecture implemented.
3.  Technologies and dependencies.
4.  Repository structure.
5.  Build instructions.
6.  QEMU execution instructions.
7.  Boot verification evidence.
8.  Implemented features.
9.  Partially implemented features.
10. Unimplemented features.
11. Known bugs and limitations.
12. Security limitations.
13. Resource usage, if measured.
14. GitHub repository URL, if published.
15. Recommended next development milestone.

Include exact commands needed to build and run the project. Do not
invent test results, resource measurements, screenshots, repository
URLs, or successful operations. \## 16. AUTONOMY AND DECISION-MAKING

You are expected to operate autonomously within the project directory.
You should:

-   Make reasonable engineering decisions.
-   Avoid unnecessary questions.
-   Prefer simple, working implementations.
-   Inspect documentation when compatibility is uncertain.
-   Validate assumptions through compilation and execution.
-   Keep the project organized.
-   Maintain clear technical documentation.
-   Preserve a working build at every major milestone.

However:

-   Never perform destructive operations on the host.
-   Never access physical disks.
-   Never modify host boot configuration.
-   Never expose credentials.
-   Never disable security protections to bypass a problem.
-   Never run arbitrary commands outside the project without assessing
    their impact.
-   Request authorization before actions with significant or
    irreversible consequences.
-   Do not grant yourself unrestricted permissions.

If a requested feature cannot be completed safely or realistically,
explain why and implement the safest useful alternative. \## FINAL
DIRECTIVE

Build CLOS v0.1 as a real, independently bootable hybrid bare-metal
operating system. The most important deliverable is not a beautiful
mockup, an architecture diagram, or a large collection of source files.
It is a working CLOS kernel that boots from its own ISO inside QEMU.
Start by inspecting the environment, then create the project and proceed
milestone by milestone. Make CLOS real before making it ambitious.
