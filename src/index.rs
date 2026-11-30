//! Index (`.git/index`): the list of files the next commit will
//! contain with their blob ids and `stat` data.
//!
//! The file, in version 2 of Git format:
//! - header: `DIRC` version (2) and the number of entries
//! - the entries, sorted by path
//! - optional extensions which are caches that Git can rebuild
//! - a checksum: the hash of everything before it

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::{Error, HashAlgorithm, Lockfile, Mode, ObjectId, Result};

/// Entry header before each file, path comes after it : ten 4-byte numbers,
/// 20-byte id and the 2-byte flags.
const ENTRY_HEADER_SIZE: usize = 62;

/// Paths this long or longer store this value as their length (4095).
/// Path is stored in the lower 12 bits of 2-byte flags.
const MAX_PATH_LENGTH: usize = 0xFFF;

/// Facts about a file from the file system in the index.
/// `status` uses them to notice changes without reading files.
/// Stat holds 9 out of 10 numbers from the header (doesn't store mode
/// because it's not filesystem data but Git)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stat {
    /// When the file metadata last changed: seconds
    pub ctime_seconds: u32,
    /// ... and nanoseconds
    pub ctime_nanoseconds: u32,
    /// When the file content last changed: seconds
    pub mtime_seconds: u32,
    /// ... and nanoseconds
    pub mtime_nanoseconds: u32,
    /// Device the file is on
    pub dev: u32,
    /// File inode number on that device
    pub ino: u32,
    /// Owner user id
    pub uid: u32,
    /// Group group id
    pub gid: u32,
    /// Size in bytes
    pub size: u32,
}

impl Stat {
    /// Takes the values from `metadata`. Get it with
    /// `fs::symlink_metadata` so a symbolic link describes itself and
    /// not its target.
    pub fn from_metadata(metadata: &fs::Metadata) -> Self {
        Self {
            ctime_seconds: metadata.ctime() as u32,
            ctime_nanoseconds: metadata.ctime_nsec() as u32,
            mtime_seconds: metadata.mtime() as u32,
            mtime_nanoseconds: metadata.mtime_nsec() as u32,
            dev: metadata.dev() as u32,
            ino: metadata.ino() as u32,
            uid: metadata.uid(),
            gid: metadata.gid(),
            size: metadata.size() as u32,
        }
    }
}

/// One file in the index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntry {
    /// Path from the top of the working folder, like `src/main.rs`
    pub path: PathBuf,
    /// File an executable or a symbolic link
    pub mode: Mode,
    /// The id of the blob with the file content
    pub id: ObjectId,
    /// File system facts from when the file was added
    pub stat: Stat,
}

/// Index of one repository.
#[derive(Debug, Default)]
pub struct Index {
    /// Entries by path (sorted by the bytes of paths which is the key)
    entries: BTreeMap<Vec<u8>, IndexEntry>,
}

impl Index {
    /// Reads the index file at `path`. Missing file is empty index
    /// like in a new repository.
    ///
    /// # Errors
    ///
    /// Returns [`Error::CorruptIndex`] if the file is broken
    /// [`Error::UnsupportedIndex`] if it uses a feature wik does not
    /// support and [`Error::Fs`] if it cannot be read.
    pub fn read(path: &Path, hasher: &dyn HashAlgorithm) -> Result<Self> {
        match fs::read(path) {
            Ok(data) => Self::parse(&data, hasher),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(source) => Err(Error::Fs {
                action: "read",
                path: path.to_path_buf(),
                source,
            }),
        }
    }

    /// The entries, sorted like in the file.
    pub fn entries(&self) -> impl Iterator<Item = &IndexEntry> {
        self.entries.values()
    }

    /// Adds `entry` or replaces the entry with the same path.
    pub fn add(&mut self, entry: IndexEntry) {
        // 1. remove everything at or inside the new path
        for path in self.paths_under(&entry.path) {
            self.remove(&path);
        }

        // 2. remove the folders above it, if they were files
        for parent in entry.path.ancestors().skip(1) {
            self.remove(parent);
        }

        // 3. put the new entry in
        self.entries.insert(path_key(&entry.path), entry);
    }

    /// Removes the entry for `path` if there is one.
    pub fn remove(&mut self, path: &Path) {
        self.entries.remove(&path_key(path));
    }

    /// The paths in the index at `path`: file itself if `path` is a
    /// file or every file inside it if `path` is a folder. An empty
    /// `path` gives every file in the index.
    pub fn paths_under(&self, path: &Path) -> Vec<PathBuf> {
        let mut paths = Vec::new();
        for entry in self.entries.values() {
            if entry.path.starts_with(path) {
                paths.push(entry.path.clone());
            }
        }
        paths
    }

    /// Writes the index into `lock` and replaces the index file with it.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Fs`] if the file cannot be written.
    pub fn write(&self, mut lock: Lockfile, hasher: &dyn HashAlgorithm) -> Result<()> {
        lock.write(&self.to_bytes(hasher))?;
        lock.commit()
    }

    /// Reads an index from the bytes of the file.
    fn parse(data: &[u8], hasher: &dyn HashAlgorithm) -> Result<Self> {
        // The last 20 bytes are the hash of everything before them
        let Some((content, checksum)) = data.split_last_chunk::<20>() else {
            return Err(corrupt("the file is too short"));
        };
        if hasher.hash(content).as_bytes() != checksum {
            return Err(corrupt("wrong checksum"));
        }

        let mut reader = Reader { data: content };

        // 1 (HEADER). 4 byte DIRC (HEADER)
        if reader.array::<4>()? != *b"DIRC" {
            return Err(corrupt("it is not an index file"));
        }

        // 2 (HEADER). 4 byte version number (2, 3, 4)
        match reader.u32()? {
            2 => {}
            3 | 4 => return Err(unsupported("index versions 3 and 4")),
            _ => return Err(corrupt("unknown version")),
        }

        let mut index = Self::default();

        // 3 (HEADER). number of entries
        let count = reader.u32()?;

        // 4. iterate through entries and add them to index
        for _ in 0..count {
            let entry = read_entry(&mut reader)?;
            index.entries.insert(path_key(&entry.path), entry);
        }

        // 5. extensions: 4-letter name, size, data
        while !reader.data.is_empty() {
            let name: [u8; 4] = reader.array()?;
            let size = reader.u32()?;
            reader.take(size as usize)?;
            // Uppercase first letter means optional (we can skip it)
            // Lowercase first letter means required, so we stop
            if !name[0].is_ascii_uppercase() {
                return Err(unsupported("split or sparse index"));
            }
        }

        Ok(index)
    }

    /// The bytes of the index file in version 2 and without extensions.
    pub fn to_bytes(&self, hasher: &dyn HashAlgorithm) -> Vec<u8> {
        let mut data = Vec::new();
        // 1 (header). DIRC name
        data.extend_from_slice(b"DIRC");

        // 2 (header). version 2
        data.extend_from_slice(&2u32.to_be_bytes());

        // 3 (header). length of entries
        data.extend_from_slice(&count(self.entries.len()).to_be_bytes());

        // entry data
        for entry in self.entries.values() {
            let start = data.len();
            let stat = entry.stat;

            let numbers = [
                stat.ctime_seconds,
                stat.ctime_nanoseconds,
                stat.mtime_seconds,
                stat.mtime_nanoseconds,
                stat.dev,
                stat.ino,
                mode_bits(entry.mode),
                stat.uid,
                stat.gid,
                stat.size,
            ];

            // 1 (entry header). stat
            for number in numbers {
                data.extend_from_slice(&number.to_be_bytes());
            }
            data.extend_from_slice(entry.id.as_bytes());

            // 2 (entry header). flags
            // Flags hold only the path length (stage 0, no other flags)
            let path = entry.path.as_os_str().as_bytes();
            let flags = path.len().min(MAX_PATH_LENGTH) as u16;
            data.extend_from_slice(&flags.to_be_bytes());

            // 3. path
            data.extend_from_slice(path);

            // 4. padding
            // 1 to 8 zero bytes so the entry length is a multiple of 8
            let padding = 8 - (data.len() - start) % 8;
            data.resize(data.len() + padding, 0);
        }

        // 4. checksum
        let checksum = hasher.hash(&data);
        data.extend_from_slice(checksum.as_bytes());
        data
    }
}

/// Reads one entry.
fn read_entry(reader: &mut Reader) -> Result<IndexEntry> {
    let ctime_seconds = reader.u32()?;
    let ctime_nanoseconds = reader.u32()?;
    let mtime_seconds = reader.u32()?;
    let mtime_nanoseconds = reader.u32()?;
    let dev = reader.u32()?;
    let ino = reader.u32()?;
    let mode = mode_from_bits(reader.u32()?)?;
    let uid = reader.u32()?;
    let gid = reader.u32()?;
    let size = reader.u32()?;
    let id = ObjectId::Sha1(reader.array()?);
    let flags = u16::from_be_bytes(reader.array()?);

    // 4 bits of the flags:
    // "assume unchanged" (used for update-index --assume-unchanged which we don't support)
    if flags & 0x8000 != 0 {
        return Err(unsupported("assume-unchanged files"));
    }
    // "extended flags" (used for git add -N in version 3)
    if flags & 0x4000 != 0 {
        return Err(corrupt("extended flags in a version 2 index"));
    }
    // and two bits for the stage (used during merge with conflict, merge not supported yet)
    if flags & 0x3000 != 0 {
        return Err(unsupported("unmerged files (a merge is not finished)"));
    }

    let length_in_flags = usize::from(flags & 0x0FFF);
    let path_length = if length_in_flags < MAX_PATH_LENGTH {
        // A short path: the flags hold its exact length.
        length_in_flags
    } else {
        // A long path: the flags only say "4095 or more" so find the end
        let Some(length) = reader.data.iter().position(|&byte| byte == 0) else {
            return Err(corrupt("a path has no end"));
        };
        length
    };

    let path = reader.take(path_length)?;

    let padding = 8 - (ENTRY_HEADER_SIZE + path_length) % 8;
    if reader.take(padding)?.iter().any(|&byte| byte != 0) {
        return Err(corrupt("wrong padding after a path"));
    }

    Ok(IndexEntry {
        path: PathBuf::from(OsStr::from_bytes(path)),
        mode,
        id,
        stat: Stat {
            ctime_seconds,
            ctime_nanoseconds,
            mtime_seconds,
            mtime_nanoseconds,
            dev,
            ino,
            uid,
            gid,
            size,
        },
    })
}

/// Reads the index file from the start piece by piece.
struct Reader<'a> {
    /// What is not read yet
    data: &'a [u8],
}

impl<'a> Reader<'a> {
    /// The next `n` bytes.
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let Some((taken, rest)) = self.data.split_at_checked(n) else {
            return Err(corrupt("the file ends too early"));
        };
        self.data = rest;
        Ok(taken)
    }

    /// The next `N` bytes as an array.
    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let Some((taken, rest)) = self.data.split_first_chunk::<N>() else {
            return Err(corrupt("the file ends too early"));
        };
        self.data = rest;
        Ok(*taken)
    }

    /// The next 4 bytes as a number with the biggest byte first.
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.array::<4>()?))
    }
}

/// Turns path to a key (by their bytes)
fn path_key(path: &Path) -> Vec<u8> {
    path.as_os_str().as_bytes().to_vec()
}

/// Mode as a number.
fn mode_bits(mode: Mode) -> u32 {
    match mode {
        Mode::File => 0o100_644,
        Mode::Executable => 0o100_755,
        Mode::Symlink => 0o120_000,
        // The index lists only files. Folders come from the paths.
        Mode::Directory => 0o040_000,
    }
}

/// The mode for a number from the index.
fn mode_from_bits(bits: u32) -> Result<Mode> {
    match bits {
        0o100_644 => Ok(Mode::File),
        0o100_755 => Ok(Mode::Executable),
        0o120_000 => Ok(Mode::Symlink),
        0o160_000 => Err(unsupported("submodules")),
        _ => Err(corrupt("unknown file mode")),
    }
}

/// The number of entries for the header.
fn count(entries: usize) -> u32 {
    u32::try_from(entries).unwrap_or(u32::MAX)
}

fn corrupt(what: &'static str) -> Error {
    Error::CorruptIndex { what }
}

fn unsupported(what: &'static str) -> Error {
    Error::UnsupportedIndex { what }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Sha1Crate;

    fn entry(path: &str) -> IndexEntry {
        IndexEntry {
            path: PathBuf::from(path),
            mode: Mode::File,
            id: ObjectId::Sha1([7; 20]),
            stat: Stat {
                ctime_seconds: 1,
                ctime_nanoseconds: 2,
                mtime_seconds: 3,
                mtime_nanoseconds: 4,
                dev: 5,
                ino: 6,
                uid: 7,
                gid: 8,
                size: 9,
            },
        }
    }

    fn index(paths: &[&str]) -> Index {
        let mut index = Index::default();
        for path in paths {
            let entry = entry(path);
            index.entries.insert(path_key(&entry.path), entry);
        }
        index
    }

    fn paths(index: &Index) -> Vec<PathBuf> {
        index.entries().map(|entry| entry.path.clone()).collect()
    }

    #[test]
    fn written_index_reads_back_the_same() {
        // Path lengths 1 to 9 cover every amount of padding
        let original = index(&[
            "a",
            "bb",
            "ccc",
            "dddd",
            "eeeee",
            "ffffff",
            "ggggggg",
            "hhhhhhhh",
            "iiiiiiiii",
        ]);
        let bytes = original.to_bytes(&Sha1Crate);

        let read = Index::parse(&bytes, &Sha1Crate).unwrap();

        let read: Vec<_> = read.entries().collect();
        let expected: Vec<_> = original.entries().collect();
        assert_eq!(read, expected);
    }

    #[test]
    fn long_paths_store_0xfff_as_length() {
        let long = "x".repeat(5000);
        let bytes = index(&[&long]).to_bytes(&Sha1Crate);

        // check that flags hold 0xFFF
        assert_eq!(&bytes[72..74], &[0x0F, 0xFF]);

        let read = Index::parse(&bytes, &Sha1Crate).unwrap();
        assert_eq!(read.entries().next().unwrap().path, PathBuf::from(long));
    }

    #[test]
    fn a_file_replaces_a_folder() {
        let mut index = index(&["b/inside.txt", "b/deeper/more.txt", "c"]);

        index.add(entry("b"));

        assert_eq!(paths(&index), ["b", "c"].map(PathBuf::from));
    }

    #[test]
    fn a_folder_replaces_a_file() {
        let mut index = index(&["a", "c"]);

        index.add(entry("a/deeper/inside.txt"));

        assert_eq!(
            paths(&index),
            ["a/deeper/inside.txt", "c"].map(PathBuf::from)
        );
    }

    #[test]
    fn entries_sort_by_bytes_like_git() {
        let index = index(&["a/b", "a-b", "a"]);

        let paths: Vec<_> = index.entries().map(|entry| entry.path.clone()).collect();

        assert_eq!(paths, ["a", "a-b", "a/b"].map(PathBuf::from));
    }
}
