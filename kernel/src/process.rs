//! A program that is loaded into its own address space.

use core::fmt;

use clos_core::elf::{self, ElfError};
use clos_core::grants::grants;
use clos_core::paging::{Access, MapError};
use clos_core::program::{Launch, MAX_ARGUMENT, STACK_SIZE, STACK_TOP};
use clos_core::syscall::{Handler, Next, Request, Services};

use crate::arch::user::{self, Context, Stop};
use crate::memory::program::AddressSpace;
use crate::memory::stack::KernelStack;

/// Why a program could not be started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadError {
    Executable(ElfError),
    ArgumentTooLong,
    Memory(MapError),
    /// There is no memory for its kernel stack, or another program has it.
    NoKernelStack,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Executable(error) => error.fmt(f),
            LoadError::ArgumentTooLong => f.write_str("the text for the program is too long"),
            LoadError::Memory(MapError::OutOfMemory) | LoadError::NoKernelStack => {
                f.write_str("there is not enough memory")
            }
            LoadError::Memory(_) => f.write_str("the program does not fit in memory"),
        }
    }
}

impl From<ElfError> for LoadError {
    fn from(error: ElfError) -> Self {
        Self::Executable(error)
    }
}

impl From<MapError> for LoadError {
    fn from(error: MapError) -> Self {
        Self::Memory(error)
    }
}

pub struct Process {
    context: Context,
    memory: AddressSpace,
    stack: KernelStack,
    handler: Handler,
}

impl Process {
    /// Checks a program and prepares it to run.
    pub fn load(launch: &Launch) -> Result<Self, LoadError> {
        let program = elf::parse(&launch.image)?;
        let argument = launch.argument.as_bytes();
        if argument.len() > MAX_ARGUMENT {
            return Err(LoadError::ArgumentTooLong);
        }
        let mut memory = AddressSpace::new()?;
        for segment in &program.segments {
            let access = Access {
                writable: segment.writable,
                executable: segment.executable,
                user: true,
            };
            memory.add(segment.address, segment.size, segment.data, access)?;
        }
        // The argument has a page of its own below the stack area, which leaves
        // one page unmapped in between to catch a stack that grows too much.
        let stack_start = STACK_TOP - STACK_SIZE;
        let argument_start = stack_start - 2 * MAX_ARGUMENT.next_multiple_of(4096) as u64;
        memory.add(stack_start, STACK_SIZE, &[], Access::WRITE)?;
        memory.add(argument_start, 1, argument, Access::READ)?;
        Ok(Self {
            context: Context::new(
                program.entry,
                STACK_TOP,
                [argument_start, argument.len() as u64],
            ),
            memory,
            stack: KernelStack::new().ok_or(LoadError::NoKernelStack)?,
            handler: Handler::new(grants(&launch.name, &launch.argument)),
        })
    }

    /// Memory of the program itself, in pages.
    pub fn frame_count(&self) -> usize {
        self.memory.frame_count()
    }

    /// Lets the program run until it needs the kernel or gets interrupted.
    pub fn run(&mut self) -> Stop {
        // SAFETY: `AddressSpace` shares the kernel's half and only adds memory of
        // its own to the other one.
        unsafe { user::run(&mut self.context, self.memory.tables(), &self.stack) }
    }

    /// Handles a system call and says how the program goes on. After
    /// [`Next::Wait`], the same request has to be handled again before the
    /// program can run.
    pub fn answer(&mut self, request: Request, services: &mut dyn Services) -> Next {
        let next = self.handler.handle(request, &mut self.memory, services);
        if let Next::Continue(result) = next {
            self.context.set_result(result);
        }
        next
    }
}
