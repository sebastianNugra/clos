//! In-memory filesystem. Everything in it is lost when the machine restarts.

use alloc::collections::BTreeMap;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::vfs::{DirectoryEntry, FileSystem, FsError, Metadata, NodeKind, Path, Usage};

pub const MAX_FILE_SIZE: usize = 4 * 1024 * 1024;
/// Memory charged for each file and directory besides its content, so that
/// empty ones cannot use up the heap either.
const NODE_COST: usize = 256;

enum Content {
    File(Vec<u8>),
    Directory(BTreeMap<String, Node>),
}

struct Node {
    content: Content,
    read_only: bool,
}

impl Node {
    fn new(content: Content) -> Self {
        Self {
            content,
            read_only: false,
        }
    }

    fn metadata(&self) -> Metadata {
        let (kind, size) = match &self.content {
            Content::File(data) => (NodeKind::File, data.len()),
            Content::Directory(entries) => (NodeKind::Directory, entries.len()),
        };
        Metadata {
            kind,
            size,
            read_only: self.read_only,
        }
    }

    fn entries(&self) -> Result<&BTreeMap<String, Node>, FsError> {
        match &self.content {
            Content::Directory(entries) => Ok(entries),
            Content::File(_) => Err(FsError::NotADirectory),
        }
    }

    /// Protects this node and everything below it.
    fn seal(&mut self) {
        self.read_only = true;
        if let Content::Directory(entries) = &mut self.content {
            entries.values_mut().for_each(Node::seal);
        }
    }
}

pub struct RamFs {
    root: Node,
    used: usize,
    capacity: usize,
}

impl RamFs {
    /// Creates an empty filesystem that uses at most `capacity` bytes.
    pub fn new(capacity: usize) -> Self {
        Self {
            root: Node::new(Content::Directory(BTreeMap::new())),
            used: 0,
            capacity,
        }
    }

    /// Makes a file or a whole directory tree read-only for good.
    pub fn seal(&mut self, path: &Path) -> Result<(), FsError> {
        self.find_mut(path.components())?.seal();
        Ok(())
    }

    fn find(&self, components: &[String]) -> Result<&Node, FsError> {
        components.iter().try_fold(&self.root, |node, name| {
            node.entries()?.get(name).ok_or(FsError::NotFound)
        })
    }

    fn find_mut(&mut self, components: &[String]) -> Result<&mut Node, FsError> {
        components
            .iter()
            .try_fold(&mut self.root, |node, name| match &mut node.content {
                Content::Directory(entries) => entries.get_mut(name).ok_or(FsError::NotFound),
                Content::File(_) => Err(FsError::NotADirectory),
            })
    }

    /// Entries of the directory at `components`, if they may be changed.
    fn writable_entries(
        &mut self,
        components: &[String],
    ) -> Result<&mut BTreeMap<String, Node>, FsError> {
        let node = self.find_mut(components)?;
        let read_only = node.read_only;
        match &mut node.content {
            Content::File(_) => Err(FsError::NotADirectory),
            Content::Directory(_) if read_only => Err(FsError::ReadOnly),
            Content::Directory(entries) => Ok(entries),
        }
    }

    /// Replaces the first `keep` bytes onwards of a file with `data`.
    fn store(&mut self, path: &Path, data: &[u8], append: bool) -> Result<(), FsError> {
        let (parent, name) = path.split_last().ok_or(FsError::IsADirectory)?;
        let (old_size, cost) = match self.find(path.components()) {
            Ok(node) => match &node.content {
                Content::Directory(_) => return Err(FsError::IsADirectory),
                Content::File(_) if node.read_only => return Err(FsError::ReadOnly),
                Content::File(old) => (old.len(), 0),
            },
            Err(FsError::NotFound) => (0, NODE_COST),
            Err(error) => return Err(error),
        };
        let kept = if append { old_size } else { 0 };
        let new_size = kept + data.len();
        if new_size > MAX_FILE_SIZE {
            return Err(FsError::FileTooLarge);
        }
        let used = self.used - old_size + new_size + cost;
        if used > self.capacity {
            return Err(FsError::NoSpace);
        }
        let node = self
            .writable_entries(parent)?
            .entry(name.to_string())
            .or_insert_with(|| Node::new(Content::File(Vec::new())));
        if let Content::File(content) = &mut node.content {
            content.truncate(kept);
            content.extend_from_slice(data);
        }
        self.used = used;
        Ok(())
    }
}

impl FileSystem for RamFs {
    fn name(&self) -> &'static str {
        "ramfs"
    }

    fn is_persistent(&self) -> bool {
        false
    }

    fn usage(&self) -> Usage {
        Usage {
            used: self.used,
            capacity: self.capacity,
        }
    }

    fn metadata(&self, path: &Path) -> Result<Metadata, FsError> {
        self.find(path.components()).map(Node::metadata)
    }

    fn list(&self, path: &Path) -> Result<Vec<DirectoryEntry>, FsError> {
        let entries = self.find(path.components())?.entries()?;
        Ok(entries
            .iter()
            .map(|(name, node)| DirectoryEntry {
                name: name.clone(),
                metadata: node.metadata(),
            })
            .collect())
    }

    fn read(&self, path: &Path) -> Result<Vec<u8>, FsError> {
        match &self.find(path.components())?.content {
            Content::File(data) => Ok(data.clone()),
            Content::Directory(_) => Err(FsError::IsADirectory),
        }
    }

    fn write(&mut self, path: &Path, data: &[u8]) -> Result<(), FsError> {
        self.store(path, data, false)
    }

    fn append(&mut self, path: &Path, data: &[u8]) -> Result<(), FsError> {
        self.store(path, data, true)
    }

    fn create_directory(&mut self, path: &Path) -> Result<(), FsError> {
        let (parent, name) = path.split_last().ok_or(FsError::AlreadyExists)?;
        let used = self.used + NODE_COST;
        let fits = used <= self.capacity;
        let entries = self.writable_entries(parent)?;
        if entries.contains_key(name) {
            return Err(FsError::AlreadyExists);
        }
        if !fits {
            return Err(FsError::NoSpace);
        }
        entries.insert(
            name.to_string(),
            Node::new(Content::Directory(BTreeMap::new())),
        );
        self.used = used;
        Ok(())
    }

    fn remove(&mut self, path: &Path) -> Result<(), FsError> {
        let (parent, name) = path.split_last().ok_or(FsError::ReadOnly)?;
        let entries = self.writable_entries(parent)?;
        let node = entries.get(name).ok_or(FsError::NotFound)?;
        if node.read_only {
            return Err(FsError::ReadOnly);
        }
        let size = match &node.content {
            Content::File(data) => data.len(),
            Content::Directory(entries) if entries.is_empty() => 0,
            Content::Directory(_) => return Err(FsError::DirectoryNotEmpty),
        };
        entries.remove(name);
        self.used -= size + NODE_COST;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(text: &str) -> Path {
        Path::root().resolve(text).unwrap()
    }

    fn fs() -> RamFs {
        RamFs::new(1024 * 1024)
    }

    #[test]
    fn files_can_be_written_read_and_listed() {
        let mut fs = fs();
        fs.create_directory(&path("/docs")).unwrap();
        fs.write(&path("/docs/b"), b"second").unwrap();
        fs.write(&path("/docs/a"), b"first").unwrap();
        fs.append(&path("/docs/a"), b" file").unwrap();
        assert_eq!(fs.read(&path("/docs/a")).unwrap(), b"first file");
        let names: Vec<String> = fs
            .list(&path("/docs"))
            .unwrap()
            .into_iter()
            .map(|entry| entry.name)
            .collect();
        assert_eq!(names, ["a", "b"]);
        fs.write(&path("/docs/a"), b"x").unwrap();
        assert_eq!(fs.metadata(&path("/docs/a")).unwrap().size, 1);
    }

    #[test]
    fn misuse_is_reported() {
        let mut fs = fs();
        fs.create_directory(&path("/d")).unwrap();
        fs.write(&path("/f"), b"").unwrap();
        assert_eq!(fs.read(&path("/missing")), Err(FsError::NotFound));
        assert_eq!(fs.read(&path("/d")), Err(FsError::IsADirectory));
        assert_eq!(fs.list(&path("/f")), Err(FsError::NotADirectory));
        assert_eq!(fs.write(&path("/"), b""), Err(FsError::IsADirectory));
        assert_eq!(fs.write(&path("/d"), b""), Err(FsError::IsADirectory));
        assert_eq!(fs.write(&path("/f/x"), b""), Err(FsError::NotADirectory));
        assert_eq!(fs.write(&path("/no/x"), b""), Err(FsError::NotFound));
        assert_eq!(fs.create_directory(&path("/")), Err(FsError::AlreadyExists));
        assert_eq!(
            fs.create_directory(&path("/f")),
            Err(FsError::AlreadyExists)
        );
        assert_eq!(fs.remove(&path("/missing")), Err(FsError::NotFound));
        assert_eq!(fs.remove(&path("/")), Err(FsError::ReadOnly));
    }

    #[test]
    fn only_empty_directories_can_be_removed() {
        let mut fs = fs();
        fs.create_directory(&path("/d")).unwrap();
        fs.write(&path("/d/f"), b"data").unwrap();
        assert_eq!(fs.remove(&path("/d")), Err(FsError::DirectoryNotEmpty));
        fs.remove(&path("/d/f")).unwrap();
        fs.remove(&path("/d")).unwrap();
        assert_eq!(fs.usage().used, 0);
    }

    #[test]
    fn sealed_trees_cannot_change() {
        let mut fs = fs();
        fs.create_directory(&path("/system")).unwrap();
        fs.write(&path("/system/version"), b"0.1").unwrap();
        fs.seal(&path("/system")).unwrap();
        let before = fs.usage();
        for result in [
            fs.write(&path("/system/version"), b"9"),
            fs.append(&path("/system/version"), b"9"),
            fs.write(&path("/system/new"), b"9"),
            fs.create_directory(&path("/system/dir")),
            fs.remove(&path("/system/version")),
            fs.remove(&path("/system")),
        ] {
            assert_eq!(result, Err(FsError::ReadOnly));
        }
        assert_eq!(fs.usage(), before);
        assert_eq!(fs.read(&path("/system/version")).unwrap(), b"0.1");
    }

    #[test]
    fn limits_hold_and_failed_writes_change_nothing() {
        let mut fs = RamFs::new(1000);
        fs.write(&path("/a"), &[1; 600]).unwrap();
        assert_eq!(fs.usage().used, 856);
        assert_eq!(fs.append(&path("/a"), &[2; 145]), Err(FsError::NoSpace));
        assert_eq!(fs.write(&path("/b"), b""), Err(FsError::NoSpace));
        assert_eq!(fs.create_directory(&path("/d")), Err(FsError::NoSpace));
        assert_eq!(fs.read(&path("/a")).unwrap(), [1; 600]);
        assert_eq!(fs.usage().used, 856);
        fs.append(&path("/a"), &[2; 144]).unwrap();
        assert_eq!(fs.usage().used, 1000);

        let mut large = RamFs::new(usize::MAX);
        assert_eq!(
            large.write(&path("/a"), &[0; MAX_FILE_SIZE + 1]),
            Err(FsError::FileTooLarge)
        );
    }
}
