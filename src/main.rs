//! CLI for wik. All logic lives in the lib.rs

use std::env;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};
use wik::{
    Change, Commit, CommitOutcome, Database, DiffAlgorithm, Error, HashAlgorithm, Head, Histogram,
    Index, InitOutcome, Lcs, Mode, Myers, Object, ObjectId, Order, Sha1Crate, Sha1Own, Status,
    author_and_committer,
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

/// Orders `log` can show commits in
#[derive(Clone, Copy, ValueEnum)]
enum OrderChoice {
    /// Newest first by committer date (Git default)
    Date,
    /// No parent before its children (Git `--topo-order`, Kahn algorithm)
    Topo,
    /// Depth-first: first parent all the way down, then the others
    Dfs,
    /// Breadth-first: parents, then grandparents, and so on
    Bfs,
}

/// Diff algorithms `diff` can use
#[derive(Clone, Copy, ValueEnum)]
enum DiffAlgorithmChoice {
    /// Myers: shortest diff, fast when the texts are similar
    Myers,
    /// Longest common subsequence: shortest diff from a full table
    Lcs,
    /// Histogram: lines up the texts on rare lines, often easier to read
    Histogram,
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

    /// Show what changed since the last commit
    Status {
        /// One line per file in the format of `git status --porcelain`
        #[arg(long)]
        porcelain: bool,
    },

    /// Show changes that are not added yet or added with `--cached`
    Diff {
        /// Compare `HEAD` with the index: what the next commit would change
        #[arg(long, visible_alias = "staged")]
        cached: bool,

        /// Compare two files anywhere no repository needed. Exits with 1
        /// if they differ.
        #[arg(long, requires = "paths", conflicts_with = "cached")]
        no_index: bool,

        /// With `--no-index`: the old file and the new file. `/dev/null`
        /// stands for missing file.
        #[arg(requires = "no_index", num_args = 2, value_names = ["OLD", "NEW"])]
        paths: Vec<PathBuf>,

        /// Which algorithm finds the changed lines
        #[arg(long, value_enum, default_value_t = DiffAlgorithmChoice::Myers)]
        diff_algorithm: DiffAlgorithmChoice,
    },

    /// Show commits reachable from commit, newest first
    Log {
        /// Commit to start from
        #[arg(default_value = "HEAD")]
        revision: String,

        /// Order of the commits
        #[arg(long, value_enum, default_value_t = OrderChoice::Date)]
        order: OrderChoice,

        /// Same as `--order=topo` under Git name
        #[arg(long, conflicts_with = "order")]
        topo_order: bool,

        /// Show at most this many commits
        #[arg(short = 'n', long)]
        max_count: Option<usize>,

        /// One line per commit: the short id and the subject
        #[arg(long)]
        oneline: bool,
    },

    /// Show the commit id that revision names point to like `HEAD~2`
    RevParse {
        /// Revision names: full id, ref like `main` or `HEAD`, then
        /// steps like `~2` (first parent twice) or `^2` (second parent)
        #[arg(required = true)]
        revisions: Vec<String>,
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
        Ok(code) => code,
        Err(err) => {
            eprintln!("fatal: {err}");
            ExitCode::from(128)
        }
    }
}

/// Runs commands
fn run(cli: Cli) -> wik::Result<ExitCode> {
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
        Command::Log {
            revision,
            order,
            topo_order,
            max_count,
            oneline,
        } => {
            let git_dir = wik::find_git_dir(&env::current_dir()?)?;
            let database = Database::new(&git_dir, hasher);
            let start = wik::resolve_revision(&git_dir, &database, &revision)?;

            let order = match order {
                _ if topo_order => Order::Topo,
                OrderChoice::Date => Order::Date,
                OrderChoice::Topo => Order::Topo,
                OrderChoice::Dfs => Order::Dfs,
                OrderChoice::Bfs => Order::Bfs,
            };
            let ids = wik::log(&database, start, order, max_count)?;

            let mut out = io::stdout().lock();
            for (number, id) in ids.into_iter().enumerate() {
                let commit = database.load_commit(id)?;
                if oneline {
                    out.write_all(wik::format_oneline(id, &commit).as_bytes())?;
                } else {
                    // Blank line between commits
                    if number > 0 {
                        writeln!(out)?;
                    }
                    out.write_all(wik::format_commit(id, &commit).as_bytes())?;
                }
            }
        }
        Command::RevParse { revisions } => {
            let git_dir = wik::find_git_dir(&env::current_dir()?)?;
            let database = Database::new(&git_dir, hasher);

            // All names are resolved first so wrong one prints nothing
            let mut ids = Vec::new();
            for revision in &revisions {
                ids.push(wik::resolve_revision(&git_dir, &database, revision)?);
            }
            let mut out = io::stdout().lock();
            for id in ids {
                writeln!(out, "{id}")?;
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
        Command::Status { porcelain } => {
            let git_dir = wik::find_git_dir(&env::current_dir()?)?;

            // in practice else never runs
            let Some(root) = git_dir.parent() else {
                return Err(Error::NotARepository);
            };

            let database = Database::new(&git_dir, hasher);
            let status = wik::status(root, &git_dir, &database)?;

            let mut out = io::stdout().lock();
            if porcelain {
                out.write_all(&status.porcelain())?;
            } else {
                print_status(&mut out, &status)?;
            }
        }
        Command::Diff {
            cached,
            no_index,
            paths,
            diff_algorithm,
        } => {
            let algorithm: &dyn DiffAlgorithm = match diff_algorithm {
                DiffAlgorithmChoice::Myers => &Myers,
                DiffAlgorithmChoice::Lcs => &Lcs,
                DiffAlgorithmChoice::Histogram => &Histogram,
            };

            // Two files anywhere. clap makes sure there are two paths.
            if no_index && let [old, new] = paths.as_slice() {
                let Some(change) = wik::diff_no_index(old, new, hasher.as_ref())? else {
                    return Ok(ExitCode::SUCCESS);
                };
                io::stdout()
                    .lock()
                    .write_all(&wik::patch(&[change], algorithm))?;
                // Like Git: 1 means the files differ
                return Ok(ExitCode::from(1));
            }

            let git_dir = wik::find_git_dir(&env::current_dir()?)?;

            // in practice else never runs
            let Some(root) = git_dir.parent() else {
                return Err(Error::NotARepository);
            };

            let database = Database::new(&git_dir, hasher);
            let changes = if cached {
                wik::diff_staged(&git_dir, &database)?
            } else {
                wik::diff_unstaged(root, &git_dir, &database)?
            };

            io::stdout()
                .lock()
                .write_all(&wik::patch(&changes, algorithm))?;
        }
    }
    Ok(ExitCode::SUCCESS)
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

/// Prints `status` in a readable form like `git status` without hints.
fn print_status(out: &mut impl Write, status: &Status) -> io::Result<()> {
    match (&status.head, status.head_commit) {
        (Head::Branch(name), _) => {
            let branch = name.strip_prefix("refs/heads/").unwrap_or(name);
            writeln!(out, "On branch {branch}")?;
        }
        (Head::Detached, Some(id)) => writeln!(out, "HEAD detached at {}", &id.to_string()[..7])?,
        (Head::Detached, None) => writeln!(out, "HEAD detached")?,
    }
    if status.head_commit.is_none() {
        writeln!(out, "\nNo commits yet")?;
    }

    let mut staged = Vec::new();
    let mut unstaged = Vec::new();
    for file in &status.files {
        if let Some(change) = file.staged {
            staged.push((change, &file.path));
        }
        if let Some(change) = file.unstaged {
            unstaged.push((change, &file.path));
        }
    }

    if !staged.is_empty() {
        writeln!(out, "\nChanges to be committed:")?;
        for (change, path) in staged {
            print_change(out, change, path)?;
        }
    }

    if !unstaged.is_empty() {
        writeln!(out, "\nChanges not staged for commit:")?;
        for (change, path) in unstaged {
            print_change(out, change, path)?;
        }
    }

    if !status.untracked.is_empty() {
        writeln!(out, "\nUntracked files:")?;
        for path in &status.untracked {
            out.write_all(b"\t")?;
            out.write_all(path)?;
            out.write_all(b"\n")?;
        }
    }

    if status.is_clean() {
        writeln!(out, "\nnothing to commit, working tree clean")?;
    }

    Ok(())
}

/// One line of the long `status` like `\tmodified:   a.txt\n`.
fn print_change(out: &mut impl Write, change: Change, path: &Path) -> io::Result<()> {
    let label = match change {
        Change::Added => "new file:   ",
        Change::Modified => "modified:   ",
        Change::Deleted => "deleted:    ",
    };
    write!(out, "\t{label}")?;
    out.write_all(path.as_os_str().as_bytes())?;
    out.write_all(b"\n")
}
