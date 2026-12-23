# Third-party components

CLOS itself is under the [MIT license](LICENSE). It includes or uses the
following work of others. The ISO carries all these licenses in `/licenses`.

## Bootloader

[Limine](https://github.com/Limine-Bootloader/Limine) 12.12.0, BSD-2-Clause, by
Mintsuki and contributors. The official binaries are downloaded during the build
and copied to the ISO without changes, with their license and their own list of
third-party software.

## Fonts

[Roboto](https://github.com/googlefonts/roboto-3-classic) 3.016 and
[Roboto Mono](https://github.com/googlefonts/RobotoMono), under the SIL Open Font
License 1.1. The files and their licenses are in `crates/clos-ui/assets`. The
kernel contains glyphs rasterised from them.

## Libraries in the kernel

The programs only contain the first entry, without `alloc`. All of them are available under the MIT license, reproduced below.

| Library | Copyright |
| --- | --- |
| Rust `core`, `alloc` and `compiler_builtins` | The Rust Project Developers and contributors |
| bit_field 0.10.4 | 2016 Philipp Oppermann |
| bitflags 2.13.2 | 2014 The Rust Project Developers |
| linked_list_allocator 0.10.6 | 2016 Philipp Oppermann |
| pc-keyboard 0.9.0 | 2020 Rust Embedded Community Developers |
| pic8259 0.11.0 | Eric Kidd |
| spin 0.12.3 | 2014 Mathijs van de Nes |
| uart_16550 0.10.0 | 2025 Philipp Schuster |
| volatile 0.4.6 | 2020 Philipp Oppermann |
| x86_64 0.15.5 | 2018 Philipp Oppermann, 2015 Gerd Zellweger |

> Permission is hereby granted, free of charge, to any person obtaining a copy of
> this software and associated documentation files (the "Software"), to deal in
> the Software without restriction, including without limitation the rights to
> use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies
> of the Software, and to permit persons to whom the Software is furnished to do
> so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all
> copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
> IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS
> FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
> COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
> IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
> CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

## Used only while building

const_fn, rustversion and fontdue with its dependencies. They are not part of the
kernel. `Cargo.lock` lists the exact versions.

## Specifications and algorithms

The boot structures follow the
[Limine boot protocol](https://github.com/Limine-Bootloader/limine-protocol). The
conversion from days to dates follows
[Howard Hinnant's algorithm](https://howardhinnant.github.io/date_algorithms.html).
