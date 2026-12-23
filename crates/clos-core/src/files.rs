//! The files that exist after every boot.

use alloc::format;

use crate::ramfs::RamFs;
use crate::vfs::{FileSystem, FsError, Path};

const STORAGE_CAPACITY: usize = 16 * 1024 * 1024;

/// Where the programs of the ISO are. Nothing else can be run.
pub const PROGRAMS: &str = "/programs";

const README: &str = "\
This filesystem lives in memory: everything you save here is lost when
the machine restarts. Try these commands:

  write /home/notes hello from CLOS
  cat /home/notes
  run hello

The /system and /programs directories are read-only.
";

/// Prepares the filesystem that the shell starts with.
pub struct InitialFiles(RamFs);

impl InitialFiles {
    pub fn new(version: &str) -> Self {
        let mut files = RamFs::new(STORAGE_CAPACITY);
        let result = (|| {
            files.write(&path("/README")?, README.as_bytes())?;
            files.create_directory(&path("/home")?)?;
            files.create_directory(&path(PROGRAMS)?)?;
            files.create_directory(&path("/system")?)?;
            files.write(
                &path("/system/version")?,
                format!("CLOS {version}\n").as_bytes(),
            )?;
            files.seal(&path("/system")?)
        })();
        debug_assert!(result.is_ok(), "initial files: {result:?}");
        Self(files)
    }

    /// Adds a program. Its content is checked when it is run.
    pub fn add_program(&mut self, name: &str, image: &[u8]) -> Result<(), FsError> {
        if name.is_empty() || name.contains('/') || name.starts_with('.') {
            return Err(FsError::InvalidPath);
        }
        self.0.write(&path(&format!("{PROGRAMS}/{name}"))?, image)
    }

    /// Protects the programs and hands the filesystem over.
    pub fn finish(mut self) -> RamFs {
        let result = path(PROGRAMS).and_then(|programs| self.0.seal(&programs));
        debug_assert!(result.is_ok(), "programs: {result:?}");
        self.0
    }
}

fn path(text: &str) -> Result<Path, FsError> {
    Path::root().resolve(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ramfs::MAX_FILE_SIZE;

    #[test]
    fn programs_cannot_be_changed_or_added_later() {
        let mut files = InitialFiles::new("0.2.0");
        files.add_program("hello", b"image").unwrap();
        let mut files = files.finish();
        let hello = path("/programs/hello").unwrap();
        assert_eq!(files.read(&hello).unwrap(), b"image");
        assert_eq!(files.write(&hello, b"other"), Err(FsError::ReadOnly));
        assert_eq!(files.append(&hello, b"more"), Err(FsError::ReadOnly));
        assert_eq!(files.remove(&hello), Err(FsError::ReadOnly));
        let new = path("/programs/new").unwrap();
        assert_eq!(files.write(&new, b"image"), Err(FsError::ReadOnly));
        assert_eq!(files.create_directory(&new), Err(FsError::ReadOnly));
        assert!(files.write(&path("/home/file").unwrap(), b"fine").is_ok());
    }

    #[test]
    fn odd_programs_are_refused() {
        let mut files = InitialFiles::new("0.2.0");
        for name in ["", ".", "..", "../home/x", "a/b", "a\nb"] {
            assert_eq!(
                files.add_program(name, b""),
                Err(FsError::InvalidPath),
                "{name:?}"
            );
        }
        let large = vec![0; MAX_FILE_SIZE + 1];
        assert_eq!(
            files.add_program("large", &large),
            Err(FsError::FileTooLarge)
        );
    }
}
