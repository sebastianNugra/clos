# CLOS

An experimental operating system for x86_64 with its own kernel, written in
Rust. It boots from its own ISO through the [Limine](https://github.com/Limine-Bootloader/Limine)
bootloader and does not contain or need Linux.

![A chat in the terminal of CLOS, here with the test server](docs/images/chat.png)

Version 0.3 is a small system that really works, not a finished one. It connects to
the Internet and opens a chat with Claude when it starts. Programs run in user mode,
isolated from the kernel, but only one at a time. The shell and the desktop are still
part of the kernel, and files live in memory only. It has been tested in QEMU and
never on physical hardware.

## Try it

You need Linux, or Ubuntu under WSL on Windows, with these packages:

```sh
sudo apt-get install gcc make curl python3 qemu-system-x86 ovmf xorriso
```

You also need [rustup](https://rustup.rs), which installs the pinned toolchain
on first use. Then:

```sh
make run        # build the ISO and boot it in QEMU with UEFI
make run-bios   # the same with BIOS
```

The ISO ends up in `build/clos.iso`. Type `help` inside CLOS to see its commands,
`run hello` to run a program, and `run probe` for a list of attacks that you can
watch CLOS stop.

### Chat with Claude or ChatGPT

CLOS opens Claude when it starts. `/exit` leads to the shell, and `claude` or
`chatgpt` open a chat again. `make run START=chatgpt` starts with ChatGPT, and
`make run START=` with the shell.

Everybody uses their own API key, from the
[Claude Console](https://platform.claude.com) or the
[OpenAI platform](https://platform.openai.com). Questions are billed to that account,
apart from any subscription. Signing in with a claude.ai account is not possible:
[Anthropic does not allow it](https://code.claude.com/docs/en/legal-and-compliance) in
programs of others.

Put the key in a file, and CLOS gets it at every start. It never becomes part of the
ISO:

```sh
mkdir -p ~/.clos && chmod 700 ~/.clos
nano ~/.clos/anthropic.key    # or openai.key
chmod 600 ~/.clos/*.key
```

Without a file, the chat asks for the key. What you type in a chat is sent to that
service. The chat cannot see files or run commands.

`fetch example.com` shows a web page as text, and `net` the state of the network.

### Make it yours

CLOS starts with the Latin American keyboard layout. Use `make run KEYBOARD=us` for
the US one, or change it at any time with the command `keyboard us`.

Colors and background can be changed inside CLOS:

```
theme clay            eight themes, each one dark or light: theme ocean light
accent ff8800         any highlight color, by name or value
wallpaper waves orange gray
```

`theme` and `wallpaper` alone list the options. They are lost on restart, so to keep
a look, build it into the ISO:

```sh
make run THEME=clay,light WALLPAPER=waves,orange,gray
```

![A theme with a custom wallpaper](docs/images/look-custom.png)

## What works

Verified in QEMU means that `make test` boots the ISO and checks it.

| Area | State |
| --- | --- |
| Boot with UEFI and BIOS | Verified in QEMU |
| Serial log, exceptions, timer, crash screen | Verified in QEMU |
| Physical frame allocator and kernel heap | Verified in QEMU, unit tested |
| Own page tables: read-only code, non-executable data, stack guard page | Verified in QEMU by provoking each fault, unit tested |
| Programs in ring 3, each in its own address space | Verified in QEMU, also from the outside |
| Attacks by programs on the kernel | Verified in QEMU: the program ends, CLOS goes on |
| System calls with bad arguments | Verified in QEMU, unit tested |
| ELF loader that refuses damaged programs | Verified in QEMU, unit tested |
| PS/2 keyboard, US and Latin American layouts | Verified in QEMU, unit tested |
| Desktop with eight themes, custom colors and five wallpapers | Verified in QEMU, unit tested |
| Shell with editing, history and completion | Verified in QEMU, unit tested |
| Files in memory, behind a VFS interface | Verified in QEMU, unit tested |
| Shutdown and restart through ACPI | Verified in QEMU |
| Permission policy and audit log | Verified in QEMU, unit tested |
| Network card, DHCP, DNS and TCP | Verified in QEMU, unit tested |
| Encrypted connections with verified servers | Verified in QEMU with a test server and an impostor, and by hand with real ones |
| Chat with Claude and ChatGPT | Verified in QEMU with a test server. With the real Claude service, only up to the rejection of a wrong key |
| Each program gets its own server and key only | Verified in QEMU, unit tested |
| Several programs at a time, programs that use files | Planned |
| Permanent storage, network, sound, mouse | Planned |

## Documentation

- [Architecture](docs/architecture/overview.md): layers, boot sequence and memory
- [Security model](docs/security/model.md): what is protected and what is not
- [Development guide](docs/development/guide.md): building, testing and debugging
- [Decisions](docs/decisions): why things are the way they are
- [Roadmap](docs/roadmap.md): a path to multitasking, storage, network and AI
- [Engineering report for 0.1](docs/report-v0.1.md): evidence, measurements and limits

## License

[MIT](LICENSE). Fonts, bootloader and libraries keep their own licenses, listed
in [THIRD_PARTY.md](THIRD_PARTY.md).
