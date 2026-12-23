//! Screen output (first milestone: panic hook only).

use core::fmt;

/// # Safety
///
/// Only for the panic path.
pub unsafe fn show_panic(_title: &str, _message: fmt::Arguments, _details: fmt::Arguments) {}
