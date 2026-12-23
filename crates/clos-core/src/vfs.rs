//! Virtual filesystem interface.
//!
//! The shell only talks to [`FileSystem`]. Version 0.1 has one implementation,
//! [`RamFs`](crate::ramfs::RamFs); a driver for persistent storage would be
//! another one.

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

pub const MAX_NAME_LENGTH: usize = 64;
pub const MAX_DEPTH: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsError {
    NotFound,
    AlreadyExists,
    NotADirectory,
    IsADirectory,
    DirectoryNotEmpty,
    InvalidPath,
    ReadOnly,
    FileTooLarge,
    NoSpace,
}

impl fmt::Display for FsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            FsError::NotFound => "no such file or directory",
            FsError::AlreadyExists => "it already exists",
            FsError::NotADirectory => "not a directory",
            FsError::IsADirectory => "is a directory",
            FsError::DirectoryNotEmpty => "the directory is not empty",
            FsError::InvalidPath => "invalid path",
            FsError::ReadOnly => "read-only",
            FsError::FileTooLarge => "the file would be too large",
            FsError::NoSpace => "no space left",
        })
    }
}

/// An absolute path without `.`, `..` or empty components.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Path {
    components: Vec<String>,
}

impl Path {
    pub const fn root() -> Self {
        Self {
            components: Vec::new(),
        }
    }

    /// Interprets `input` relative to this path. Going above the root stays at
    /// the root.
    pub fn resolve(&self, input: &str) -> Result<Path, FsError> {
        let mut components = if input.starts_with('/') {
            Vec::new()
        } else {
            self.components.clone()
        };
        for component in input.split('/') {
            match component {
                "" | "." => {}
                ".." => {
                    components.pop();
                }
                name if name.len() > MAX_NAME_LENGTH || name.chars().any(char::is_control) => {
                    return Err(FsError::InvalidPath);
                }
                name => components.push(name.to_string()),
            }
        }
        if components.len() > MAX_DEPTH {
            return Err(FsError::InvalidPath);
        }
        Ok(Path { components })
    }

    pub fn components(&self) -> &[String] {
        &self.components
    }

    /// Directory that contains this path and the name within it.
    pub fn split_last(&self) -> Option<(&[String], &str)> {
        let (name, parent) = self.components.split_last()?;
        Some((parent, name))
    }

    /// Whether this path is `ancestor` or lies below it.
    pub fn starts_with(&self, ancestor: &Path) -> bool {
        self.components.starts_with(&ancestor.components)
    }
}

impl fmt::Display for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.components.is_empty() {
            return f.write_str("/");
        }
        self.components
            .iter()
            .try_for_each(|component| write!(f, "/{component}"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    File,
    Directory,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Metadata {
    pub kind: NodeKind,
    /// Bytes in a file, or entries in a directory.
    pub size: usize,
    pub read_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectoryEntry {
    pub name: String,
    pub metadata: Metadata,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Usage {
    pub used: usize,
    pub capacity: usize,
}

/// Operations every filesystem provides.
pub trait FileSystem {
    /// Short name of the implementation, for display.
    fn name(&self) -> &'static str;
    /// Whether the content survives a restart.
    fn is_persistent(&self) -> bool;
    fn usage(&self) -> Usage;
    fn metadata(&self, path: &Path) -> Result<Metadata, FsError>;
    /// Entries of a directory, sorted by name.
    fn list(&self, path: &Path) -> Result<Vec<DirectoryEntry>, FsError>;
    fn read(&self, path: &Path) -> Result<Vec<u8>, FsError>;
    /// Creates the file or replaces its content.
    fn write(&mut self, path: &Path, data: &[u8]) -> Result<(), FsError>;
    /// Adds to the end of a file, which is created if needed.
    fn append(&mut self, path: &Path, data: &[u8]) -> Result<(), FsError>;
    fn create_directory(&mut self, path: &Path) -> Result<(), FsError>;
    /// Removes a file or an empty directory.
    fn remove(&mut self, path: &Path) -> Result<(), FsError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_normalised() {
        let home = Path::root().resolve("/home/user").unwrap();
        for (input, expected) in [
            ("", "/home/user"),
            (".", "/home/user"),
            ("..", "/home"),
            ("../../../..", "/"),
            ("notes.txt", "/home/user/notes.txt"),
            ("//etc///motd/", "/etc/motd"),
            ("/a/./b/../c", "/a/c"),
        ] {
            assert_eq!(
                home.resolve(input).unwrap().to_string(),
                expected,
                "{input}"
            );
        }
    }

    #[test]
    fn hostile_paths_are_rejected() {
        let root = Path::root();
        assert_eq!(root.resolve("a\0b"), Err(FsError::InvalidPath));
        assert_eq!(root.resolve("a\nb"), Err(FsError::InvalidPath));
        assert_eq!(root.resolve(&"x".repeat(65)), Err(FsError::InvalidPath));
        assert_eq!(root.resolve(&"d/".repeat(17)), Err(FsError::InvalidPath));
        assert!(root.resolve(&"d/".repeat(16)).is_ok());
    }
}
