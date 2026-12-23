//! The CLOS kernel.

#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

extern crate alloc;

mod arch;
mod boot;
mod checks;
mod display;
mod drivers;
mod machine;
mod memory;
mod network;
mod panic;
mod process;
mod random;
mod serial;
mod session;

use alloc::boxed::Box;

use boot::BootInfo;
use checks::Check;
use clos_core::appearance::Appearance;
use clos_core::files::InitialFiles;
use clos_core::keyboard::Layout;
use clos_core::ramfs::RamFs;
use clos_core::shell::Shell;
use clos_ui::splash::Splash;
use clos_ui::theme::Theme;
use display::Screen;
use machine::Machine;
use session::{Options, Session};

use crate::arch::{power, timer};
use crate::drivers::keyboard;

/// Heap for everything except the screen buffers.
const BASE_HEAP: usize = 32 * 1024 * 1024;
/// How long each boot step stays on screen, so that it can be read.
const STEP_MS: u64 = 220;

/// Called by the entry stub on the kernel's own stack.
extern "C" fn kernel_main() -> ! {
    serial::init();
    log!("boot", "CLOS {} is starting", env!("CARGO_PKG_VERSION"));
    let info = match BootInfo::collect() {
        Ok(info) => info,
        Err(error) => panic!("unusable boot information: {error:?}"),
    };
    log!(
        "boot",
        "loaded by {} {} from {}",
        info.bootloader_name,
        info.bootloader_version,
        info.firmware.name()
    );
    // SAFETY: first and only call, with interrupts disabled since boot.
    unsafe { arch::init() };
    log!("cpu", "{}", arch::cpu::brand().as_str());
    init_memory(&info);
    arch::enable_interrupts();

    let look = appearance(&info);
    let mut progress = Progress::new(&info, Theme::new(&look));
    // First, because everything that waits depends on the timer.
    progress.step("Testing interrupts", || required(checks::interrupts()));
    progress.step("Checking memory protection", || {
        required(checks::memory_protection())
    });
    progress.step("Testing memory", || required(checks::memory_allocation()));
    progress.step("Reading firmware tables", || match power::init(info.rsdp) {
        Ok(features) if features.soft_off.is_some() => Ok(()),
        Ok(_) => Err("no soft-off"),
        Err(_) => Err("no usable ACPI tables"),
    });
    let mut keyboard_works = false;
    progress.step("Connecting the keyboard", || {
        let result = arch::without_interrupts(keyboard::init);
        keyboard_works = result.is_ok();
        result.map_err(|error| match error {
            keyboard::KeyboardError::NoController => "no PS/2 controller",
            keyboard::KeyboardError::NoKeyboard => "no PS/2 keyboard",
        })
    });
    let layout = keyboard_layout(&info);
    let mut shell = None;
    let mut network = None;
    progress.step("Starting the network", || {
        log!("random", "secure sources: {}", random::init());
        network = Some(network::start(&info)?);
        Ok(())
    });
    progress.step("Preparing files", || {
        let (files, result) = initial_files();
        shell = Some(Shell::new(Box::new(files), layout, look));
        result
    });

    let (Some(screen), Some(shell)) = (progress.finish(), shell) else {
        log!(
            "boot",
            "ready, but there is no usable display to show a session on"
        );
        arch::halt_forever()
    };
    let machine = Machine::new(&info, keyboard_works);
    let options = Options {
        mirror: info.has_flag("clos.mirror"),
        network,
        credentials: network::credentials(),
    };
    let session = Session::start(screen, machine, shell, options);
    log!("boot", "desktop ready after {} ms", timer::uptime_ms());
    if let Some(fault) = info.option("clos.test") {
        checks::provoke(fault);
    }
    session.run(info.option("clos.start"))
}

/// The files to start with, and whether all programs of the ISO are among them.
fn initial_files() -> (RamFs, Check) {
    let mut files = InitialFiles::new(env!("CARGO_PKG_VERSION"));
    let mut result = Ok(());
    for (name, image) in boot::programs() {
        match files.add_program(name, image) {
            Ok(()) => log!(
                "files",
                "program {name}, {} KiB",
                image.len().div_ceil(1024)
            ),
            Err(error) => {
                log!("files", "program {name}: {error}");
                result = Err("a program could not be stored");
            }
        }
    }
    (files.finish(), result)
}

/// Layout chosen with `clos.keyboard=` on the kernel command line.
fn keyboard_layout(info: &BootInfo) -> Layout {
    let Some(name) = info.option("clos.keyboard") else {
        return Layout::default();
    };
    Layout::from_name(name).unwrap_or_else(|| {
        log!("input", "unknown keyboard layout: {name}");
        Layout::default()
    })
}

/// Look chosen on the kernel command line, with the same words as the commands
/// of the shell but separated by commas: `clos.theme=clay,light`.
fn appearance(info: &BootInfo) -> Appearance {
    let mut look = Appearance::default();
    let words = |key: &str| {
        info.option(key)
            .unwrap_or("")
            .split(',')
            .filter(|w| !w.is_empty())
    };
    let results = [
        look.set_theme(words("clos.theme")),
        words("clos.accent").try_for_each(|word| look.set_accent(word)),
        look.set_wallpaper(words("clos.wallpaper")),
    ];
    for problem in results.into_iter().filter_map(Result::err) {
        log!("ui", "{problem}");
    }
    look
}

fn init_memory(info: &BootInfo) {
    memory::set_direct_map(info.hhdm_offset);
    for region in boot::memory_map() {
        log!(
            "memory",
            "{:#014x}..{:#014x} {}",
            region.base,
            region.end(),
            region.kind.name()
        );
    }
    let screen = info.framebuffer.as_ref().map_or(0, Screen::heap_needed);
    // SAFETY: each of these runs once, in the order they document.
    let result = unsafe {
        memory::frames::init().expect("no usable memory");
        memory::paging::init().expect("cannot build the page tables");
        memory::heap::init(BASE_HEAP + screen)
    };
    result.expect("not enough memory for the kernel heap");
    // SAFETY: the kernel's own page tables are active. They give programs access
    // to nothing.
    for (name, on) in unsafe { arch::cpu::protect() } {
        log!(
            "cpu",
            "{name} {}",
            if on { "is on" } else { "is not available" }
        );
    }
    log!(
        "memory",
        "{} KiB managed, {} KiB heap",
        memory::frames::stats().managed / 1024,
        memory::heap::stats().size / 1024
    );
}

/// A failed check of the kernel's own foundations is not something to boot past.
fn required(check: Check) -> Check {
    if let Err(problem) = check {
        panic!("boot check failed: {problem}");
    }
    check
}

/// Runs the boot steps and shows them on the boot screen, if there is one.
struct Progress {
    screen: Option<Screen>,
    theme: Theme,
    started_ms: u64,
    done: usize,
}

impl Progress {
    const STEPS: usize = 7;

    fn new(info: &BootInfo, theme: Theme) -> Self {
        let screen = match info.framebuffer {
            Ok(framebuffer) => {
                log!("display", "{} x {}", framebuffer.width, framebuffer.height);
                let mut screen = Screen::new(framebuffer);
                Splash::prepare(&mut screen.canvas(), &theme);
                screen.present_all();
                Some(screen)
            }
            Err(error) => {
                log!("display", "not available: {error:?}");
                None
            }
        };
        Self {
            screen,
            theme,
            started_ms: timer::uptime_ms(),
            done: 0,
        }
    }

    fn step(&mut self, name: &str, work: impl FnOnce() -> Check) {
        self.draw(name);
        match work() {
            Ok(()) => log!("boot", "[ ok ] {name}"),
            Err(problem) => log!("boot", "[warn] {name}: {problem}"),
        }
        self.done += 1;
        if self.screen.is_some() {
            let end = timer::uptime_ms() + STEP_MS;
            while timer::uptime_ms() < end {
                self.draw(name);
                timer::sleep_ms(12);
            }
        }
    }

    fn draw(&mut self, message: &str) {
        if let Some(screen) = &mut self.screen {
            let splash = Splash {
                elapsed_ms: timer::uptime_ms() - self.started_ms,
                done: self.done,
                steps: Self::STEPS,
                message,
            };
            let area = splash.draw(&mut screen.canvas(), &self.theme);
            screen.present(area);
        }
    }

    fn finish(self) -> Option<Screen> {
        debug_assert_eq!(self.done, Self::STEPS);
        self.screen
    }
}
