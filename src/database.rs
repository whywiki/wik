//! The object database. Objects are stored inside `.git/objects`

use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;

use crate::error::IoResultExt;
use crate::{Commit, Error, HashAlgorithm, Object, ObjectId, Result, Tree};

/// Object database of one repository (`.git/objects`).
///
/// It owns the hash function so every object it stores gets its
/// id from the same implementation
pub struct Database {
    objects_dir: PathBuf,
    hasher: Box<dyn HashAlgorithm>,
}

impl Database {
    /// Creates a database for the objects in `git_dir/objects`.
    ///
    /// `git_dir` is the repository `.git` directory and `hasher`
    /// computes the id of every object this database stores.
    pub fn new(git_dir: &Path, hasher: Box<dyn HashAlgorithm>) -> Self {
        Self {
            objects_dir: git_dir.join("objects"),
            hasher,
        }
    }

    /// Checks if object with this id is in database
    pub fn contains(&self, id: ObjectId) -> bool {
        let (_, path) = self.object_location(id);

        path.exists()
    }

    /// Where the object with this id is stored:
    /// - folder - `objects/<first 2 hex chars>`
    /// - file - `objects/<...>/<other 38 hex chars>`
    fn object_location(&self, id: ObjectId) -> (PathBuf, PathBuf) {
        let hex = id.to_string();

        let (dir_name, file_name) = hex.split_at(2);
        let dir = self.objects_dir.join(dir_name);
        let path = dir.join(file_name);

        (dir, path)
    }

    /// Stores `object` as loose object and returns its id
    ///
    /// The object is compressed with zlib and written to
    /// `objects/<first 2 hex chars>/<other 38 chars>` by using a temp file
    /// in the same directory so no reader ever sees a half-written object.
    /// If the object already exists nothing is written
    ///
    /// # Errors
    ///
    /// Returns [`Error::Fs`](crate::Error::Fs) if the object cannot be written
    pub fn store(&self, object: &Object) -> Result<ObjectId> {
        // 1. Serialize once (`<type> <len>\0<content>`). Same bytes are used
        //    getting id and compression for the file
        let content = object.serialize();
        let id = self.hasher.hash(&content);

        // 2. Path from the id: `objects/<first 2 hex chars>/<other 38>`
        let (dir, path) = self.object_location(id);

        // 3. Same id == same content. No need to write again
        if path.exists() {
            return Ok(id);
        }

        // 4. Write compressed bytes to a temp file in the same directory
        //    so the final step is an instant rename and not a copy. If
        //    anything fails here, the temp file is deleted when `temp`
        //    is dropped
        fs::create_dir_all(&dir).context("mkdir", &dir)?;
        let mut temp = tempfile::Builder::new()
            .prefix("tmp_obj_")
            // read-only for everyone (`-r--r--r--`) like Git objects
            .permissions(fs::Permissions::from_mode(0o444))
            .tempfile_in(&dir)
            .context("create a temporary file in", &dir)?;

        temp.write_all(&compress(&content)?)
            .context("write", temp.path())?;

        // 5. Give the temp file its final name without overwriting so
        //    no reader sees a half-written object
        match temp.persist_noclobber(&path) {
            Ok(_) => Ok(id),
            // Another process stored the same object at the same time
            Err(err) if err.error.kind() == io::ErrorKind::AlreadyExists => Ok(id),
            // Other error
            Err(err) => Err(err.error).context("write", &path),
        }
    }

    /// Stores `commit` and returns its id.
    ///
    /// The commit tree and parents must already be in the database.
    /// For now this only checks that they exist not that the tree is
    /// really a tree and the parents are really commits.
    ///
    /// # Errors
    ///
    /// Returns [`Error::MissingObject`] if the tree or a parent is not in
    /// the database and [`Error::Fs`] if the commit cannot be written.
    pub fn store_commit(&self, commit: Commit) -> Result<ObjectId> {
        // The tree and every parent must already be stored
        if !self.contains(commit.tree) {
            return Err(Error::MissingObject { id: commit.tree });
        }
        for &parent in &commit.parents {
            if !self.contains(parent) {
                return Err(Error::MissingObject { id: parent });
            }
        }

        self.store(&Object::Commit(commit))
    }

    /// The hash function this database uses for ids.
    pub fn hasher(&self) -> &dyn HashAlgorithm {
        self.hasher.as_ref()
    }

    /// Reads the object `id` as it is stored: its type (`blob`, `tree` or
    /// `commit`) and its content
    ///
    /// # Errors
    ///
    /// Returns [`Error::MissingObject`] if there is no such object
    /// [`Error::BadObject`] if it is broken or a tag and [`Error::Fs`] if
    /// the file cannot be read.
    pub fn read_raw(&self, id: ObjectId) -> Result<(&'static str, Vec<u8>)> {
        let (_, path) = self.object_location(id);
        let compressed = match fs::read(&path) {
            Ok(compressed) => compressed,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                return Err(Error::MissingObject { id });
            }
            Err(source) => {
                return Err(Error::Fs {
                    action: "read",
                    path,
                    source,
                });
            }
        };

        let mut data = Vec::new();
        if ZlibDecoder::new(&compressed[..])
            .read_to_end(&mut data)
            .is_err()
        {
            return Err(bad(id, "it is not zlib data"));
        }

        // `<type> <size>\0<content>`
        let Some(zero) = data.iter().position(|&byte| byte == 0) else {
            return Err(bad(id, "it has no header"));
        };
        let content = data[zero + 1..].to_vec();
        let Ok(header) = str::from_utf8(&data[..zero]) else {
            return Err(bad(id, "its header is broken"));
        };
        let Some((kind, size)) = header.split_once(' ') else {
            return Err(bad(id, "its header is broken"));
        };
        let kind = match kind {
            "blob" => "blob",
            "tree" => "tree",
            "commit" => "commit",
            "tag" => return Err(bad(id, "it is a tag, which wik does not read")),
            _ => return Err(bad(id, "its type is unknown")),
        };
        if size.parse() != Ok(content.len()) {
            return Err(bad(id, "its size is wrong"));
        }

        Ok((kind, content))
    }

    /// Reads the object `id` and parses it.
    ///
    /// # Errors
    ///
    /// The same as [`Database::read_raw`] and [`Error::BadObject`] if a
    /// tree or commit cannot be parsed.
    pub fn load(&self, id: ObjectId) -> Result<Object> {
        let (kind, content) = self.read_raw(id)?;
        let parsed = match kind {
            "blob" => return Ok(Object::Blob(content)),
            "tree" => Tree::parse(&content).map(Object::Tree),
            _ => Commit::parse(&content).map(Object::Commit),
        };
        match parsed {
            Ok(object) => Ok(object),
            Err(what) => Err(bad(id, what)),
        }
    }

    /// Reads the blob `id`: the content of a file.
    ///
    /// # Errors
    ///
    /// The same as [`Database::read_raw`] and [`Error::BadObject`] if the
    /// object is not a blob.
    pub fn load_blob(&self, id: ObjectId) -> Result<Vec<u8>> {
        match self.read_raw(id)? {
            ("blob", content) => Ok(content),
            _ => Err(bad(id, "it is not a blob")),
        }
    }

    /// Reads the commit `id`.
    ///
    /// # Errors
    ///
    /// The same as [`Database::load`] and [`Error::BadObject`] if the
    /// object is not a commit.
    pub fn load_commit(&self, id: ObjectId) -> Result<Commit> {
        match self.load(id)? {
            Object::Commit(commit) => Ok(commit),
            _ => Err(bad(id, "it is not a commit")),
        }
    }

    /// Reads the tree `id`.
    ///
    /// # Errors
    ///
    /// The same as [`Database::load`] and [`Error::BadObject`] if the
    /// object is not a tree.
    pub fn load_tree(&self, id: ObjectId) -> Result<Tree> {
        match self.load(id)? {
            Object::Tree(tree) => Ok(tree),
            _ => Err(bad(id, "it is not a tree")),
        }
    }
}

/// Compresses `data` with zlib at the fastest level (Git default
/// for loose objects)
fn compress(data: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(data)?;
    Ok(encoder.finish()?)
}

fn bad(id: ObjectId, what: &'static str) -> Error {
    Error::BadObject { id, what }
}
