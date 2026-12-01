//! CLI for wik. All logic lives in the lib.rs

use std::env;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};
use wik::{
    Commit, CommitOutcome, Database, Error, HashAlgorithm, Head, Index, InitOutcome, Mode, Object,
    ObjectId, Sha1Crate, Sha1Own, author_and_committer,
};

/// wik: git compatible Version Control System
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Which implementation computes hashes
    #[arg(long, global = true, value_enum, default_value_t = HashImpl::Crate)]
    hash_impl: HashImpl,

    #[command(subcommand)]
    command: Command,
}

/// Which implementation of the has function to use. The ids are the same
/// the choice only affects how they are computed
#[derive(Clone, Copy, ValueEnum)]
enum HashImpl {
    /// The sha1 crate from the RustCrypto project
    Crate,
    /// wik own implementation
    Own,
}

#[derive(Subcommand)]
enum Command {
    /// Creates an empty Wik repository
    Init {
        /// Directory to create the repository in
        #[arg(default_value = ".")]
        path: PathBuf,
    },

    /// Calculate the object id of files as blobs
    HashObject {
        /// Also write the objects into repository object database
        #[arg(short)]
        write: bool,

        /// Files to hash
        #[arg(required = true)]
        paths: Vec<PathBuf>,
    },

    /// Create a commit object from a tree and print its id
    CommitTree {
        /// The id of the tree to commit
        tree: ObjectId,

        /// The id of a parent commit (can be given more than once)
        #[arg(short = 'p')]
        parents: Vec<ObjectId>,

        /// The commit message. Without it the message is read from stdin
        #[arg(short = 'm')]
        message: Option<String>,
    },

    /// Record the files in the index as a new commit
    Commit {
        /// The commit message
        #[arg(short = 'm')]
        message: String,
    },

    /// Show the type, size or content of an object
    CatFile {
        #[command(flatten)]
        show: CatFileShow,

        /// The id of the object
        object: ObjectId,
    },

    /// Show the files in the index
    LsFiles {
        /// Also show mode, blob id and stage of each file
        #[arg(short = 's', long = "stage")]
        stage: bool,
    },

    /// Add files to the index
    Add {
        /// The files or folder to add
        #[arg(required = true)]
        paths: Vec<PathBuf>,
    },
}

/// What `cat-file` shows. Only one must be given.
#[derive(Args)]
#[group(required = true, multiple = false)]
struct CatFileShow {
    /// Show the type
    #[arg(short = 't')]
    kind: bool,

    /// Show the size of the content in bytes
    #[arg(short = 's')]
    size: bool,

    /// Show the content in a readable form
    #[arg(short = 'p')]
    pretty: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("fatal: {err}");
            ExitCode::from(128)
        }
    }
}

/// Runs commands
fn run(cli: Cli) -> wik::Result<()> {
    let hasher: Box<dyn HashAlgorithm> = match cli.hash_impl {
        HashImpl::Crate => Box::new(Sha1Crate),
        HashImpl::Own => Box::new(Sha1Own),
    };

    match cli.command {
        Command::Init { path } => match wik::init(&path)? {
            InitOutcome::Created(git_dir) => {
                println!("Initialized empty Wik repository in {}/", git_dir.display());
            }
            InitOutcome::Reinitialized(git_dir) => {
                println!(
                    "Reinitialized existing Wik repository in {}/",
                    git_dir.display()
                );
            }
        },
        Command::HashObject { write, paths } => {
            if write {
                let git_dir = wik::find_git_dir(&env::current_dir()?)?;
                let database = Database::new(&git_dir, hasher);
                for path in &paths {
                    let id = database.store(&Object::blob_from_file(path)?)?;
                    println!("{id}");
                }
            } else {
                for path in &paths {
                    let id = wik::hash_file(path, hasher.as_ref())?;
                    println!("{id}");
                }
            }
        }
        Command::CommitTree {
            tree,
            parents,
            message,
        } => {
            let git_dir = wik::find_git_dir(&env::current_dir()?)?;
            let database = Database::new(&git_dir, hasher);

            // Like Git `-m` gets a newline at the end and stdin is used as it is
            let message = match message {
                Some(text) => format!("{text}\n"),
                None => {
                    let mut text = String::new();
                    io::stdin().read_to_string(&mut text)?;
                    text
                }
            };

            let (author, committer) =
                wik::author_and_committer(|name| env::var(name).ok(), wik::now())?;
            let commit = Commit {
                tree,
                parents,
                author,
                committer,
                message,
            };
            println!("{}", database.store_commit(commit)?);
        }
        Command::Commit { message } => {
            let git_dir = wik::find_git_dir(&env::current_dir()?)?;

            let database = Database::new(&git_dir, hasher);

            let (author, committer) = author_and_committer(|name| env::var(name).ok(), wik::now())?;

            let outcome = wik::commit(
                &git_dir,
                &database,
                author,
                committer,
                format!("{message}\n"),
            )?;

            println!("{}", summary(&outcome, &message));
        }
        Command::CatFile { show, object } => {
            let git_dir = wik::find_git_dir(&env::current_dir()?)?;

            let database = Database::new(&git_dir, hasher);

            let (kind, content) = database.read_raw(object)?;

            let mut out = io::stdout().lock();
            // 1. -t flag - type
            if show.kind {
                writeln!(out, "{kind}")?;
            // 2. -s flag - size
            } else if show.size {
                writeln!(out, "{}", content.len())?;
            // 3. -p flag - show content
            } else if let Object::Tree(tree) = database.load(object)? {
                // A tree is shown one entry per line
                for entry in tree.entries() {
                    let kind = if entry.mode == Mode::Directory {
                        "tree"
                    } else {
                        "blob"
                    };
                    // Git shows the folder mode `40000` as `040000`
                    write!(out, "{:0>6} {kind} {}\t", entry.mode.as_str(), entry.id)?;
                    out.write_all(entry.name.as_bytes())?;
                    out.write_all(b"\n")?;
                }
            } else {
                // Blobs and commits are shown as they are stored
                out.write_all(&content)?;
            }
        }
        Command::LsFiles { stage } => {
            let git_dir = wik::find_git_dir(&env::current_dir()?)?;

            let index = Index::read(&git_dir.join("index"), hasher.as_ref())?;

            let mut out = io::stdout().lock();
            for entry in index.entries() {
                // For now, the stage is always 0 because `Index::read` refuses
                // files with any other stages yet.
                if stage {
                    write!(out, "{} {} 0\t", entry.mode.as_str(), entry.id)?;
                }

                out.write_all(entry.path.as_os_str().as_bytes())?;
                out.write_all(b"\n")?;
            }
        }
        Command::Add { paths } => {
            let cwd = env::current_dir()?;
            let git_dir = wik::find_git_dir(&cwd)?;

            // in practice else never runs
            let Some(root) = git_dir.parent() else {
                return Err(Error::NotARepository);
            };

            let mut repo_paths = Vec::new();
            for path in &paths {
                repo_paths.push(wik::repo_path(root, &cwd, path)?);
            }

            let database = Database::new(&git_dir, hasher);
            wik::add(root, &git_dir, &database, &repo_paths)?;
        }
    }
    Ok(())
}

/// Line Git prints after commit like
/// `[main (root-commit) 9du67sa] first commit`
fn summary(outcome: &CommitOutcome, message: &str) -> String {
    let place = match &outcome.head {
        Head::Branch(name) => name.strip_prefix("refs/heads/").unwrap_or(name),
        Head::Detached => "detached HEAD",
    };
    let root = if outcome.root { " (root-commit)" } else { "" };
    let id = outcome.id.to_string();
    let short_id = &id[..7];

    let mut subject = Vec::new();
    for line in message.lines() {
        if line.trim().is_empty() {
            if subject.is_empty() {
                continue;
            }
            break;
        }
        subject.push(line);
    }

    format!("[{place}{root} {short_id}] {}", subject.join(" "))
}
