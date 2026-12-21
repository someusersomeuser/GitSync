use flutter_rust_bridge::DartFnFuture;
use git2::{
    BranchType, CertificateCheckStatus, Cred, DiffOptions, ErrorCode, FetchOptions, PushOptions,
    RemoteCallbacks, Repository, RepositoryState, ResetType, Signature, Status, StatusOptions,
    SubmoduleUpdateOptions, Tree,
};
use osshkeys::{KeyPair, KeyType};
use ssh_key::{HashAlg, LineEnding, PrivateKey};
use std::{
    collections::HashMap,
    env, fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Instant,
};
use uuid::Uuid;

pub struct Commit {
    pub timestamp: i64,
    pub author_username: String,
    pub author_email: String,
    pub reference: String,
    pub commit_message: String,
    pub additions: i32,
    pub deletions: i32,
    pub unpulled: bool,
    pub unpushed: bool,
    pub tags: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Diff {
    pub insertions: i32,
    pub deletions: i32,
    pub diff_parts: HashMap<String, HashMap<String, String>>,
}

pub struct WorkdirDiffLine {
    pub line_index: i32,
    pub origin: String,
    pub content: String,
    pub old_lineno: i32,
    pub new_lineno: i32,
    pub is_staged: bool,
}

pub struct WorkdirFileDiff {
    pub file_path: String,
    pub insertions: i32,
    pub deletions: i32,
    pub is_binary: bool,
    pub lines: Vec<WorkdirDiffLine>,
}

pub enum ConflictType {
    Text,
}

// Also add to lib/api/logger.dart:21
pub enum LogType {
    TEST,

    Global,
    AccessibilityService,

    SelectDirectory,
    GetRepos,
    Sync,
    SyncException,

    Clone,
    UpdateSubmodules,
    FetchRemote,
    PullFromRepo,
    Stage,
    Unstage,
    RecommendedAction,
    Commit,
    PushToRepo,
    ForcePull,
    ForcePush,
    DownloadAndOverwrite,
    UploadAndOverwrite,
    DiscardChanges,
    UntrackAll,
    CommitDiff,
    FileDiff,
    RecentCommits,
    ConflictingFiles,
    UncommittedFiles,
    StagedFiles,
    AbortMerge,
    BranchName,
    BranchNames,
    SetRemoteUrl,
    CheckoutBranch,
    CreateBranch,
    RenameBranch,
    DeleteBranch,
    ReadGitIgnore,
    WriteGitIgnore,
    ReadGitInfoExclude,
    WriteGitInfoExclude,
    GetDisableSsl,
    SetDisableSsl,
    GenerateKeyPair,
    GetRemoteUrlLink,
    DiscardDir,
    DiscardGitIndex,
    DiscardFetchHead,
    PruneCorruptedObjects,
    GetSubmodules,
    HasGitFilters,
    DownloadChanges,
    UploadChanges,
    ListRemotes,
    AddRemote,
    DeleteRemote,
    RenameRemote,
    InitRepo,
    CreateBranchFromCommit,
    CheckoutCommit,
    CreateTag,
    RevertCommit,
    AmendCommit,
    UndoCommit,
    ResetToCommit,
    CherryPickCommit,
    SquashCommits,
    WorkdirFileDiff,
    StageFileLines,
}

trait WithLine {
    fn safe_wline(self, line: u32) -> Result<Self, git2::Error>
    where
        Self: Sized;
}

const BACKTRACE_MARKER: &str = "\nStack backtrace:\n";

fn append_backtrace(error: git2::Error, line: u32) -> git2::Error {
    if error.message().contains(BACKTRACE_MARKER) {
        return error;
    }

    let backtrace = std::backtrace::Backtrace::force_capture();
    let message = error.message();
    git2::Error::from_str(&format!(
        "{} (at line {}){}\n{}",
        message, line, BACKTRACE_MARKER, backtrace
    ))
}

impl<T> WithLine for Result<T, git2::Error> {
    fn safe_wline(self, line: u32) -> Result<Self, git2::Error> {
        Ok(self.map_err(|e| append_backtrace(e, line)))
    }
}

macro_rules! swl {
    ($expr:expr) => {
        ($expr).safe_wline(line!())?
    };
}

pub async fn commit_list_run_with_lock(
    queue_dir: &str,
    index: i32,
    priority: i32,
    fn_name: &str,
    function: impl Fn() -> DartFnFuture<Option<Vec<Commit>>> + Send + Sync + 'static,
) -> Result<Option<Vec<Commit>>, git2::Error> {
    run_with_lock(queue_dir, index, priority, fn_name, function).await
}

pub async fn string_list_run_with_lock(
    queue_dir: &str,
    index: i32,
    priority: i32,
    fn_name: &str,
    function: impl Fn() -> DartFnFuture<Option<Vec<String>>> + Send + Sync + 'static,
) -> Result<Option<Vec<String>>, git2::Error> {
    run_with_lock(queue_dir, index, priority, fn_name, function).await
}

pub async fn string_int_list_run_with_lock(
    queue_dir: &str,
    index: i32,
    priority: i32,
    fn_name: &str,
    function: impl Fn() -> DartFnFuture<Option<Vec<(String, i32)>>> + Send + Sync + 'static,
) -> Result<Option<Vec<(String, i32)>>, git2::Error> {
    run_with_lock(queue_dir, index, priority, fn_name, function).await
}

pub async fn string_conflicttype_list_run_with_lock(
    queue_dir: &str,
    index: i32,
    priority: i32,
    fn_name: &str,
    function: impl Fn() -> DartFnFuture<Option<Vec<(String, ConflictType)>>> + Send + Sync + 'static,
) -> Result<Option<Vec<(String, ConflictType)>>, git2::Error> {
    run_with_lock(queue_dir, index, priority, fn_name, function).await
}

pub async fn string_pair_run_with_lock(
    queue_dir: &str,
    index: i32,
    priority: i32,
    fn_name: &str,
    function: impl Fn() -> DartFnFuture<Option<(String, String)>> + Send + Sync + 'static,
) -> Result<Option<(String, String)>, git2::Error> {
    run_with_lock(queue_dir, index, priority, fn_name, function).await
}

pub async fn string_run_with_lock(
    queue_dir: &str,
    index: i32,
    priority: i32,
    fn_name: &str,
    function: impl Fn() -> DartFnFuture<Option<String>> + Send + Sync + 'static,
) -> Result<Option<String>, git2::Error> {
    run_with_lock(queue_dir, index, priority, fn_name, function).await
}

pub async fn int_run_with_lock(
    queue_dir: &str,
    index: i32,
    priority: i32,
    fn_name: &str,
    function: impl Fn() -> DartFnFuture<Option<i32>> + Send + Sync + 'static,
) -> Result<Option<i32>, git2::Error> {
    run_with_lock(queue_dir, index, priority, fn_name, function).await
}

pub async fn bool_run_with_lock(
    queue_dir: &str,
    index: i32,
    priority: i32,
    fn_name: &str,
    function: impl Fn() -> DartFnFuture<Option<bool>> + Send + Sync + 'static,
) -> Result<Option<bool>, git2::Error> {
    run_with_lock(queue_dir, index, priority, fn_name, function).await
}

pub async fn void_run_with_lock(
    queue_dir: &str,
    index: i32,
    priority: i32,
    fn_name: &str,
    function: impl Fn() -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    run_with_lock(queue_dir, index, priority, fn_name, function).await
}

async fn run_with_lock<T: Default>(
    queue_dir: &str,
    index: i32,
    priority: i32,
    fn_name: &str,
    function: impl Fn() -> DartFnFuture<T> + Send + Sync + 'static,
) -> Result<T, git2::Error> {
    use nix::fcntl::{Flock, FlockArg};
    use std::fs;
    use std::io::{Read, Seek, SeekFrom, Write};

    let queues_dir = format!("{}/queues", queue_dir);
    fs::create_dir_all(&queues_dir)
        .map_err(|e| git2::Error::from_str(&format!("Failed to create queues directory: {}", e)))?;

    let queue_file_path = format!("{}/flock_queue_{}", queues_dir, index);

    let identifier = format!("{}:{}:{}", priority, fn_name, Uuid::new_v4());

    let initial_file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .open(&queue_file_path)
        .map_err(|e| git2::Error::from_str(&format!("Failed to open queue file: {}", e)))?;

    let mut flock = match Flock::lock(initial_file, FlockArg::LockExclusive) {
        Ok(flock) => flock,
        Err((_file, err)) => {
            return Err(git2::Error::from_str(&format!(
                "Error locking file: {}",
                err
            )))
        }
    };

    let mut queue_contents = String::new();

    flock
        .read_to_string(&mut queue_contents)
        .map_err(|e| git2::Error::from_str(&format!("Failed to read queue file: {}", e)))?;

    let mut queue_entries: Vec<_> = queue_contents
        .split('\n')
        .filter(|entry| !entry.trim().is_empty())
        .collect();

    let new_priority: i32 = priority;
    if new_priority == 1 {
        queue_entries = queue_entries
            .into_iter()
            .enumerate()
            .filter(|(i, entry)| {
                if *i == 0 {
                    true
                } else {
                    let parts: Vec<&str> = entry.split(':').collect();
                    if parts.len() >= 2 {
                        parts[0] != "1" || parts[1] != fn_name
                    } else {
                        true
                    }
                }
            })
            .map(|(_, e)| e)
            .collect();
    }

    let insert_index = queue_entries
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, entry)| {
            let entry_priority: i32 = entry.split(':').next().unwrap_or("0").parse().unwrap_or(0);
            new_priority > entry_priority
        })
        .map(|(idx, _)| idx)
        .unwrap_or(queue_entries.len());

    let final_insert_index = if queue_entries.len() > 0 {
        std::cmp::max(1, insert_index)
    } else {
        0
    };

    if final_insert_index > queue_entries.len() {
        queue_entries.push(&identifier);
    } else {
        queue_entries.insert(final_insert_index, &identifier);
    }

    flock
        .seek(SeekFrom::Start(0))
        .map_err(|e| git2::Error::from_str(&format!("Failed to seek queue file: {}", e)))?;
    flock
        .set_len(0)
        .map_err(|e| git2::Error::from_str(&format!("Failed to truncate queue file: {}", e)))?;
    flock
        .write_all(queue_entries.join("\n").as_bytes())
        .map_err(|e| git2::Error::from_str(&format!("Failed to write queue file: {}", e)))?;

    flock
        .unlock()
        .map_err(|(_, e)| git2::Error::from_str(&format!("Failed to unlock queue file: {}", e)))?;

    const MAX_WAIT_SECS: u64 = 600;
    const PROBE_INTERVAL_SECS: u64 = 30;
    let overall_start = std::time::Instant::now();
    let mut last_probe_time = std::time::Instant::now();
    let active_lock_path = format!("{}/flock_active_{}", queues_dir, index);

    // _active_flock drops AFTER _guard (declared second) — preserving correct drop order.
    // Drop order: _guard first (removes queue entry), then _active_flock (releases flock).
    let _active_flock = loop {
        let should_probe = last_probe_time.elapsed().as_secs() >= PROBE_INTERVAL_SECS;
        let hard_timeout = overall_start.elapsed().as_secs() >= MAX_WAIT_SECS;

        if should_probe || hard_timeout {
            last_probe_time = std::time::Instant::now();

            let probe_queue_file = match fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&queue_file_path)
            {
                Ok(f) => f,
                Err(_) => {
                    // Transient error — skip this probe cycle
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    continue;
                }
            };

            let mut probe_queue_flock = match Flock::lock(probe_queue_file, FlockArg::LockExclusive)
            {
                Ok(f) => f,
                Err(_) => {
                    // Transient error — skip this probe cycle
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    continue;
                }
            };

            // Probe the active lock file (non-blocking)
            let probe_result = match fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .open(&active_lock_path)
            {
                Ok(f) => Some(Flock::lock(f, FlockArg::LockExclusiveNonblock)),
                Err(_) => None,
            };

            match probe_result {
                Some(Ok(probe_flock)) => {
                    // Probe succeeded — no operation is actively running.
                    // Only evict position 0 if it's not us (it's a dead entry).
                    let _ = probe_flock.unlock();

                    let mut queue_contents = String::new();
                    let _ = probe_queue_flock.read_to_string(&mut queue_contents);
                    let entries: Vec<&str> = queue_contents
                        .split('\n')
                        .filter(|e| !e.trim().is_empty())
                        .collect();

                    if entries.first().is_some_and(|e| *e != identifier) {
                        let remaining: Vec<&str> = entries[1..].to_vec();
                        let _ = probe_queue_flock.seek(SeekFrom::Start(0));
                        let _ = probe_queue_flock.set_len(0);
                        let _ = probe_queue_flock.write_all(remaining.join("\n").as_bytes());
                    }

                    let _ = probe_queue_flock.unlock();
                    continue;
                }
                Some(Err(_)) | None => {
                    // Active lock is held (or probe file inaccessible).
                    if hard_timeout {
                        // Self-evict and silently give up — next sync will retry
                        let mut queue_contents = String::new();
                        let _ = probe_queue_flock.read_to_string(&mut queue_contents);
                        let queue_entries: Vec<_> = queue_contents
                            .split('\n')
                            .filter(|e| !e.trim().is_empty() && *e != identifier)
                            .collect();
                        let _ = probe_queue_flock.seek(SeekFrom::Start(0));
                        let _ = probe_queue_flock.set_len(0);
                        let _ = probe_queue_flock.write_all(queue_entries.join("\n").as_bytes());
                        let _ = probe_queue_flock.unlock();

                        return Ok(T::default());
                    }
                    let _ = probe_queue_flock.unlock();
                }
            }
        }

        let read_file = match fs::OpenOptions::new().read(true).open(&queue_file_path) {
            Ok(f) => f,
            Err(e) => {
                return Err(git2::Error::from_str(&format!(
                    "Failed to open queue file during poll: {}",
                    e
                )))
            }
        };

        let mut read_flock = match Flock::lock(read_file, FlockArg::LockExclusive) {
            Ok(read_flock) => read_flock,
            Err((_, e)) => {
                return Err(git2::Error::from_str(&format!(
                    "Failed to lock queue file during poll: {}",
                    e
                )))
            }
        };

        let mut string = String::new();
        read_flock.read_to_string(&mut string).unwrap_or(0);

        if !string.contains(&*identifier) {
            let _ = read_flock.unlock();
            return Ok(T::default());
        }

        if string.starts_with(&identifier) {
            let _ = read_flock.unlock();

            // Try non-blocking active lock — if previous op is still releasing,
            // we'll catch it on the next 100ms poll.
            let active_file = match fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .open(&active_lock_path)
            {
                Ok(f) => f,
                Err(_) => {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    continue;
                }
            };
            match Flock::lock(active_file, FlockArg::LockExclusiveNonblock) {
                Ok(flock) => break flock,
                Err(_) => {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    continue;
                }
            }
        }

        let _ = read_flock.unlock();

        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    };

    struct QueueCleanupGuard {
        queue_file_path: String,
        identifier: String,
    }

    impl Drop for QueueCleanupGuard {
        fn drop(&mut self) {
            let cleanup = || -> Result<(), Box<dyn std::error::Error>> {
                let mut flock = match Flock::lock(
                    fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(&self.queue_file_path)?,
                    FlockArg::LockExclusive,
                ) {
                    Ok(flock) => flock,
                    Err((_file, err)) => return Err(Box::new(err)),
                };

                let mut queue_contents = String::new();
                flock.read_to_string(&mut queue_contents)?;

                let queue_entries: Vec<_> = queue_contents
                    .split('\n')
                    .filter(|entry| *entry != self.identifier && !entry.trim().is_empty())
                    .collect();

                flock.seek(SeekFrom::Start(0))?;
                flock.set_len(0)?;
                flock.write_all(queue_entries.join("\n").as_bytes())?;
                if let Err((_, err)) = flock.unlock() {
                    return Err(Box::new(err) as Box<dyn std::error::Error>);
                }
                Ok(())
            };

            if let Err(e) = cleanup() {
                eprintln!("Warning: failed to cleanup queue entry: {}", e);
            }
        }
    }

    let _guard = QueueCleanupGuard {
        queue_file_path: queue_file_path.clone(),
        identifier: identifier.clone(),
    };

    let result = function().await;

    Ok(result)
}

pub async fn is_locked(queue_dir: &str, index: i32) -> Result<Option<String>, git2::Error> {
    use nix::fcntl::{Flock, FlockArg};
    use std::fs;
    use std::io::Read;
    let queue_file_path = format!("{}/queues/flock_queue_{}", queue_dir, index);

    let file = match fs::OpenOptions::new().read(true).open(&queue_file_path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(git2::Error::from_str(&format!(
                "Error opening queue file: {}",
                e
            )))
        }
    };

    let mut read_flock = match Flock::lock(file, FlockArg::LockExclusive) {
        Ok(flock) => flock,
        Err((_file, err)) => {
            return Err(git2::Error::from_str(&format!(
                "Error locking file for reading: {}",
                err
            )))
        }
    };

    let mut queue_contents = String::new();
    read_flock
        .read_to_string(&mut queue_contents)
        .map_err(|e| git2::Error::from_str(&format!("Error reading queue file: {}", e)))?;

    let queue_entries: Vec<&str> = queue_contents
        .split('\n')
        .filter(|entry| !entry.trim().is_empty())
        .collect();

    if let Some(first_entry) = queue_entries.get(0) {
        let parts: Vec<&str> = first_entry.split(':').collect();
        if parts.len() >= 2 {
            let priority: i32 = parts[0].parse().unwrap_or(0);
            if priority == 3 {
                return Ok(Some(parts[1].to_string()));
            }
        }
    }

    Ok(None)
}

/// Clear stale queue files using flock-based liveness detection.
///
/// For each `flock_queue_{index}` file in the queues directory:
/// 1. Try a non-blocking exclusive flock on the corresponding `flock_active_{index}`.
/// 2. If the flock succeeds, no operation is actively running for that repo,
///    so the queue file is safe to truncate.
/// 3. If the flock fails (EWOULDBLOCK), an operation is in progress —
///    leave the queue file alone.
///
/// The OS automatically releases flocks when a process dies, so crashed
/// processes are correctly detected as "not running".
pub fn clear_stale_locks(queue_dir: &str, force: bool) -> Result<(), git2::Error> {
    use nix::fcntl::{Flock, FlockArg};
    use std::fs;
    use std::io::{Seek, SeekFrom, Write};

    let queues_dir = format!("{}/queues", queue_dir);
    let dir = match fs::read_dir(&queues_dir) {
        Ok(d) => d,
        Err(_) => return Ok(()), // No queues directory yet — nothing to clear
    };

    for entry in dir {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };

        let file_name = entry.file_name();
        let name = file_name.to_string_lossy();

        // Only process queue files, not active files
        if !name.starts_with("flock_queue_") {
            continue;
        }

        if force {
            // Debug mode: skip flock probe, clear unconditionally.
            // Hot restart keeps the native process alive so flocks from
            // the previous Dart session are still held, making the probe
            // return EWOULDBLOCK for zombie operations.
            if let Ok(queue_file) = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(entry.path())
            {
                if let Ok(mut queue_flock) = Flock::lock(queue_file, FlockArg::LockExclusive) {
                    let _ = queue_flock.seek(SeekFrom::Start(0));
                    let _ = queue_flock.set_len(0);
                    let _ = queue_flock.unlock();
                }
            }
            continue;
        }

        let index_str = name.trim_start_matches("flock_queue_");
        let active_file_path = format!("{}/flock_active_{}", queues_dir, index_str);

        // Try non-blocking flock on the active file
        let active_file = match fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .open(&active_file_path)
        {
            Ok(f) => f,
            Err(_) => continue,
        };

        match Flock::lock(active_file, FlockArg::LockExclusiveNonblock) {
            Ok(active_flock) => {
                // Flock succeeded — no active operation. Truncate the queue file.
                if let Ok(queue_file) = fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(entry.path())
                {
                    if let Ok(mut queue_flock) = Flock::lock(queue_file, FlockArg::LockExclusive) {
                        let _ = queue_flock.seek(SeekFrom::Start(0));
                        let _ = queue_flock.set_len(0);
                        let _ = queue_flock.write_all(b"");
                        let _ = queue_flock.unlock();
                    }
                }
                // Release the active flock probe
                let _ = active_flock.unlock();
            }
            Err(_) => {
                // Flock failed (EWOULDBLOCK) — active operation in progress.
                // Leave the queue file alone.
            }
        }
    }

    Ok(())
}

pub fn init(homepath: Option<String>) {
    if let Some(path) = homepath {
        unsafe { env::set_var("RUST_BACKTRACE", "1") };
        unsafe { env::set_var("HOME", path) };
    }

    flutter_rust_bridge::setup_default_user_utils();

    unsafe {
        git2::opts::set_verify_owner_validation(false).unwrap();
    }

    if let Ok(mut config) = git2::Config::open_default() {
        let _ = config.set_str("safe.directory", "*");
    }

    ensure_empty_known_hosts();
}

fn ensure_empty_known_hosts() {
    let Ok(home) = env::var("HOME") else { return };
    let ssh_dir = PathBuf::from(home).join(".ssh");
    let known_hosts = ssh_dir.join("known_hosts");

    if !ssh_dir.exists() {
        if fs::create_dir_all(&ssh_dir).is_err() {
            return;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&ssh_dir, fs::Permissions::from_mode(0o700));
        }
    }

    if !known_hosts.exists() {
        if fs::write(&known_hosts, b"").is_err() {
            return;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&known_hosts, fs::Permissions::from_mode(0o600));
        }
    }
}

fn get_default_callbacks<'cb>(
    provider: Option<&'cb String>,
    credentials: Option<&'cb (String, String)>,
) -> RemoteCallbacks<'cb> {
    let mut callbacks = RemoteCallbacks::new();

    callbacks.certificate_check(|_, _| Ok(CertificateCheckStatus::CertificateOk));

    if let (Some(provider), Some(credentials)) = (provider, credentials) {
        callbacks.credentials(move |_url, username_from_url, _allowed_types| {
            if provider == "SSH" {
                let username = username_from_url.unwrap_or("git");
                let key = credentials.1.as_str();
                if !key.contains("-----BEGIN") {
                    return Err(git2::Error::from_str(
                        "SSH key is not in PEM format (missing '-----BEGIN' header)",
                    ));
                }
                Cred::ssh_key_from_memory(
                    username,
                    None,
                    key,
                    if credentials.0.is_empty() {
                        None
                    } else {
                        Some(credentials.0.as_str())
                    },
                )
            } else {
                Cred::userpass_plaintext(credentials.0.as_str(), credentials.1.as_str())
            }
        });
    }

    callbacks
}

fn set_author(repo: &Repository, author: &(String, String)) {
    let mut config = repo.config().unwrap();
    config.set_str("user.name", &author.0).unwrap();
    config.set_str("user.email", &author.1).unwrap();
}

fn parse_oid(repo: &Repository, sha: &str) -> Result<git2::Oid, git2::Error> {
    git2::Oid::from_str_ext(sha, repo.object_format())
}

fn oid_hex_len(repo: &Repository) -> usize {
    match repo.object_format() {
        git2::ObjectFormat::Sha1 => 40,
        _ => 64,
    }
}

fn _log(
    log: Arc<impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static>,
    log_type: LogType,
    message: String,
) {
    flutter_rust_bridge::spawn(async move {
        log(log_type, message).await;
    });
}

pub async fn get_submodule_paths(path_string: String) -> Result<Vec<String>, git2::Error> {
    let repo = swl!(Repository::open(path_string))?;
    if repo.is_bare() {
        return Ok(Vec::new());
    }
    let mut paths = Vec::new();

    for mut submodule in swl!(repo.submodules())? {
        swl!(submodule.reload(false))?;
        if let Some(path) = submodule.path().to_str() {
            paths.push(path.to_string());
        }
    }

    Ok(paths)
}


fn compare_pack_prefix_with_reference(path: &Path, reference: &Path) -> String {
    use std::io::Read;

    let pack_dir = path.join(".git").join("objects").join("pack");
    let shared_pack = match fs::read_dir(&pack_dir) {
        Ok(entries) => entries.flatten().find_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("pack_git2_") {
                Some(entry.path())
            } else {
                None
            }
        }),
        Err(error) => return format!("pack_reference_compare_error=pack_dir: {}", error),
    };
    let shared_pack = match shared_pack {
        Some(path) => path,
        None => return "pack_reference_compare_error=temporary pack not found".to_string(),
    };
    let shared_size = match fs::metadata(&shared_pack) {
        Ok(metadata) => metadata.len(),
        Err(error) => return format!("pack_reference_compare_error=shared metadata: {}", error),
    };
    let reference_size = match fs::metadata(reference) {
        Ok(metadata) => metadata.len(),
        Err(error) => return format!("pack_reference_compare_error=reference metadata: {}", error),
    };
    let compare_len = shared_size.min(reference_size);
    let mut shared_file = match fs::File::open(&shared_pack) {
        Ok(file) => file,
        Err(error) => return format!("pack_reference_compare_error=shared open: {}", error),
    };
    let mut reference_file = match fs::File::open(reference) {
        Ok(file) => file,
        Err(error) => return format!("pack_reference_compare_error=reference open: {}", error),
    };
    let mut offset = 0u64;
    let mut shared_buf = [0u8; 8192];
    let mut reference_buf = [0u8; 8192];
    while offset < compare_len {
        let count = (compare_len - offset).min(shared_buf.len() as u64) as usize;
        if let Err(error) = shared_file.read_exact(&mut shared_buf[..count]) {
            return format!("pack_reference_compare_error=shared read at {}: {}", offset, error);
        }
        if let Err(error) = reference_file.read_exact(&mut reference_buf[..count]) {
            return format!("pack_reference_compare_error=reference read at {}: {}", offset, error);
        }
        if shared_buf[..count] != reference_buf[..count] {
            let mismatch = (0..count)
                .find(|index| shared_buf[*index] != reference_buf[*index])
                .unwrap_or(0);
            return format!(
                "pack_reference_first_mismatch={} shared_size={} reference_size={}",
                offset + mismatch as u64,
                shared_size,
                reference_size
            );
        }
        offset += count as u64;
    }
    format!(
        "pack_reference_prefix_match={} shared_size={} reference_size={}",
        compare_len, shared_size, reference_size
    )
}

fn clone_pack_diagnostics(path: &Path) -> String {
    use std::io::{Read, Seek, SeekFrom};

    let git_dir = path.join(".git");
    let pack_dir = git_dir.join("objects").join("pack");
    let mut report = format!(
        "Clone diagnostics: destination={} git_dir={} pack_dir={}\n",
        path.display(), git_dir.display(), pack_dir.display()
    );

    match fs::read_dir(&pack_dir) {
        Ok(entries) => for entry in entries {
            match entry {
                Ok(entry) => {
                    let file_path = entry.path();
                    let name = entry.file_name().to_string_lossy().into_owned();
                    match entry.metadata() {
                        Ok(metadata) if metadata.is_file() => {
                            report.push_str(&format!("file={} size={} bytes\n", name, metadata.len()));
                            if name.starts_with("pack_git2_") || file_path.extension().is_some_and(|ext| ext == "pack") {
                                match fs::File::open(&file_path) {
                                    Ok(mut file) => {
                                        let mut header = [0u8; 12];
                                        match file.read_exact(&mut header) {
                                            Ok(()) => report.push_str(&format!(
                                                "  pack_header={}\n",
                                                header.iter().map(|b| format!("{:02x}", b)).collect::<String>()
                                            )),
                                            Err(error) => report.push_str(&format!("  pack_header_read_error={}\n", error)),
                                        }
                                        let len = metadata.len();
                                        if len >= 20 {
                                            match file.seek(SeekFrom::End(-20)) {
                                                Ok(_) => {
                                                    let mut trailer = [0u8; 20];
                                                    match file.read_exact(&mut trailer) {
                                                        Ok(()) => report.push_str(&format!(
                                                            "  pack_trailer={}\n",
                                                            trailer.iter().map(|b| format!("{:02x}", b)).collect::<String>()
                                                        )),
                                                        Err(error) => report.push_str(&format!("  trailer_read_error={}\n", error)),
                                                    }
                                                }
                                                Err(error) => report.push_str(&format!("  trailer_seek_error={}\n", error)),
                                            }
                                        } else {
                                            report.push_str("  pack_too_short_for_sha1_trailer\n");
                                        }
                                    }
                                    Err(error) => report.push_str(&format!("  pack_open_error={}\n", error)),
                                }
                            }
                        }
                        Ok(_) => report.push_str(&format!("entry={} (not a regular file)\n", name)),
                        Err(error) => report.push_str(&format!("entry={} metadata_error={}\n", name, error)),
                    }
                }
                Err(error) => report.push_str(&format!("directory_entry_error={}\n", error)),
            }
        },
        Err(error) => report.push_str(&format!("pack_directory_error={}\n", error)),
    }
    report
}


/// Compare sequential and seek-based reads. FNV-1a is diagnostic, not cryptographic.
#[cfg(debug_assertions)]
fn inspect_pack_io(path: &Path) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = match fs::File::open(path) { Ok(file) => file, Err(e) => return format!("pack_io_open=FAIL {}", e) };
    let mut bytes = Vec::new();
    if let Err(e) = file.read_to_end(&mut bytes) { return format!("pack_io_sequential=FAIL {}", e); }
    let mut hash = 0xcbf29ce484222325u64;
    for byte in &bytes { hash ^= *byte as u64; hash = hash.wrapping_mul(0x100000001b3); }
    let mut checks = Vec::new();
    for offset in [0usize, bytes.len()/2, bytes.len().saturating_sub(64)] {
        let start = offset.min(bytes.len()); let count = (bytes.len()-start).min(64);
        if let Err(e) = file.seek(SeekFrom::Start(start as u64)) { return format!("pack_io_seek=FAIL offset={} error={}", start, e); }
        let mut sample = vec![0u8; count];
        if let Err(e) = file.read_exact(&mut sample) { return format!("pack_io_random_read=FAIL offset={} error={}", start, e); }
        if sample != bytes[start..start+count] { return format!("pack_io_random_read=MISMATCH offset={} count={}", start, count); }
        checks.push(format!("{}+{}", start, count));
    }
    format!("pack_io=OK size={} fnv1a64={:016x} seek_checks={}", bytes.len(), hash, checks.join(","))
}

#[cfg(debug_assertions)]
fn snapshot_live_pack(path: &Path, root: &Path, progress: i32) -> String {
    // During a clone the temporary file is commonly named pack_git2_<id>
    // and has no extension. Do not restrict discovery to finalized *.pack files.
    // Check both layouts because libgit2 may receive either the worktree path
    // or the git-directory path depending on clone mode.
    let pack_dirs = [
        path.join(".git").join("objects").join("pack"),
        path.join("objects").join("pack"),
    ];
    let mut candidates = Vec::new();
    let mut directory_errors = Vec::new();
    for pack_dir in &pack_dirs {
        match fs::read_dir(pack_dir) {
            Ok(entries) => {
                for entry in entries.flatten() {
                    let candidate = entry.path();
                    let name = entry.file_name().to_string_lossy().into_owned();
                    let is_pack = name.starts_with("pack_git2_")
                        || candidate.extension().is_some_and(|ext| ext == "pack");
                    if is_pack && entry.metadata().is_ok_and(|metadata| metadata.is_file()) {
                        let modified = entry.metadata().and_then(|metadata| metadata.modified()).ok();
                        candidates.push((modified, candidate));
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => directory_errors.push(format!("{}: {}", pack_dir.display(), error)),
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    let Some((_, candidate)) = candidates.into_iter().next() else {
        let errors = if directory_errors.is_empty() {
            "no pack_git2_* or *.pack candidate".to_string()
        } else {
            directory_errors.join("; ")
        };
        return format!("live_pack_snapshot=not_found path={} detail={}", path.display(), errors);
    };

    if let Err(error) = fs::create_dir_all(root) {
        return format!("live_pack_snapshot=FAIL create_dir={} error={}", root.display(), error);
    }
    let target = root.join(format!("progress-{}-{}.pack", progress, Uuid::new_v4()));
    if let Err(error) = fs::copy(&candidate, &target) {
        return format!("live_pack_snapshot=FAIL source={} error={}", candidate.display(), error);
    }
    let source_idx = candidate.with_extension("idx");
    let target_idx = target.with_extension("idx");
    let idx = if source_idx.is_file() {
        match fs::copy(&source_idx, &target_idx) {
            Ok(_) => "copied".to_string(),
            Err(error) => format!("copy_failed:{}", error),
        }
    } else {
        "not_yet_available".to_string()
    };
    let size = fs::metadata(&target).map(|metadata| metadata.len()).unwrap_or(0);
    format!(
        "live_pack_snapshot={} source={} size={} idx={}",
        target.display(),
        candidate.display(),
        size,
        idx
    )
}

#[cfg(test)]
mod pack_snapshot_tests {
    use super::snapshot_live_pack;
    use std::{fs, path::PathBuf};
    use uuid::Uuid;

    #[test]
    fn snapshot_finds_extensionless_libgit2_temporary_pack_in_git_dir() {
        let root = std::env::temp_dir().join(format!("gitsync-pack-snapshot-{}", Uuid::new_v4()));
        let repository = root.join("destination");
        let pack_dir = repository.join(".git").join("objects").join("pack");
        let snapshot_dir = root.join("snapshots");
        fs::create_dir_all(&pack_dir).expect("create git pack directory");
        let source = pack_dir.join("pack_git2_fixture");
        let expected = b"PACK\0\0\0\x02fixture bytes";
        fs::write(&source, expected).expect("write extensionless temporary pack");

        let report = snapshot_live_pack(&repository, &snapshot_dir, 61);
        assert!(report.starts_with("live_pack_snapshot="), "{report}");
        let saved = report
            .strip_prefix("live_pack_snapshot=")
            .and_then(|value| value.split_whitespace().next())
            .map(PathBuf::from)
            .expect("snapshot path in report");
        assert_eq!(fs::read(saved).expect("read snapshot"), expected);

        let _ = fs::remove_dir_all(root);
    }
}

#[cfg(debug_assertions)]
fn replay_saved_pack_indexer(pack: &Path, private_root: &Path, shared_root: &Path) -> String {
    use std::io::Write;
    fn run_one(source: &Path, root: &Path) -> String {
        let dir = root.join(format!("gitsync-indexer-replay-{}", Uuid::new_v4()));
        if let Err(e) = fs::create_dir_all(&dir) { return format!("FAIL create_dir {}", e); }
        let input = dir.join("input.pack");
        if let Err(e) = fs::copy(source, &input) { return format!("FAIL copy {}", e); }
        let bytes = match fs::read(&input) { Ok(bytes) => bytes, Err(e) => return format!("FAIL read {}", e) };
        let mut indexer = match git2::Indexer::new(None, &dir, 0, true) { Ok(indexer) => indexer, Err(e) => return format!("FAIL indexer_init {}", e) };
        if let Err(e) = indexer.write_all(&bytes) { return format!("FAIL append size={} error={}", bytes.len(), e); }
        match indexer.commit() { Ok(checksum) => format!("OK size={} checksum={}", bytes.len(), checksum), Err(e) => format!("FAIL commit size={} error={}", bytes.len(), e) }
    }
    let private = run_one(pack, private_root);
    let shared = run_one(pack, shared_root);
    format!("saved_pack_indexer_private={}\nsaved_pack_indexer_shared={}", private, shared)
}
/// Exercise libgit2's *pack read* path against the exact same complete pack
/// on two Android filesystems. The reference clone produced the pack+idx in
/// app-private storage; we copy that pair to each probe directory and ask the
/// ODB to read every object by OID. This goes through libgit2's pack reader
/// (including its mmap window path), unlike std::fs::read.
#[cfg(debug_assertions)]
fn probe_pack_reads_on_filesystems(
    reference_pack: &Path,
    private_root: &Path,
    shared_parent: &Path,
) -> String {
    fn run_one(pack: &Path, root: &Path) -> Result<(usize, u64, String), String> {
        let repo_path = root.join(format!("gitsync-pack-read-probe-{}", Uuid::new_v4()));
        fs::create_dir_all(&repo_path).map_err(|e| format!("create repo: {}", e))?;
        let repo = git2::Repository::init_bare(&repo_path)
            .map_err(|e| format!("init bare repo: {}", e))?;
        let pack_dir = repo_path.join("objects").join("pack");
        fs::create_dir_all(&pack_dir).map_err(|e| format!("create pack dir: {}", e))?;
        let target_pack = pack_dir.join("probe.pack");
        let target_idx = pack_dir.join("probe.idx");
        fs::copy(pack, &target_pack).map_err(|e| format!("copy pack: {}", e))?;
        let source_idx = pack.with_extension("idx");
        fs::copy(&source_idx, &target_idx).map_err(|e| format!("copy idx: {}", e))?;

        let idx = fs::read(&target_idx).map_err(|e| format!("read idx: {}", e))?;
        if idx.len() < 8 + 1024 || idx[..4] != [0xff, 0x74, 0x4f, 0x63] {
            return Err(format!("unsupported or invalid pack index ({} bytes)", idx.len()));
        }
        let version = u32::from_be_bytes(idx[4..8].try_into().unwrap());
        if version != 2 {
            return Err(format!("pack index version {} is not v2", version));
        }
        let count = u32::from_be_bytes(idx[8 + 255 * 4..8 + 256 * 4].try_into().unwrap()) as usize;
        let oid_start: usize = 8 + 1024;
        let oid_end = oid_start.checked_add(count.checked_mul(20).ok_or("OID table overflow")?)
            .ok_or("OID table overflow")?;
        if oid_end > idx.len() {
            return Err(format!("truncated OID table: count={} idx_size={}", count, idx.len()));
        }

        let io_report = inspect_pack_io(&target_pack);
        let odb = repo.odb().map_err(|e| format!("open ODB: {}", e))?;
        let mut bytes_read = 0u64;
        for i in 0..count {
            let start = oid_start + i * 20;
            let oid = git2::Oid::from_bytes(&idx[start..start + 20])
                .map_err(|e| format!("parse OID {}: {}", i, e))?;
            let object = odb.read(oid)
                .map_err(|e| format!("ODB read failed at object {}/{} ({}): {}", i + 1, count, oid, e))?;
            bytes_read += object.data().len() as u64;
        }
        drop(odb);
        drop(repo);
        let _ = fs::remove_dir_all(&repo_path);
        Ok((count, bytes_read, io_report))
    }

    let private = run_one(reference_pack, private_root);
    let shared = run_one(reference_pack, shared_parent);
    format!(
        "pack_read_probe_private={}\npack_read_probe_shared={}\n",
        match private {
            Ok((count, bytes, io)) => format!("OK objects={} bytes={} {}", count, bytes, io),
            Err(error) => format!("FAIL {}", error),
        },
        match shared {
            Ok((count, bytes, io)) => format!("OK objects={} bytes={} {}", count, bytes, io),
            Err(error) => format!("FAIL {}", error),
        },
    )
}

#[cfg(debug_assertions)]
fn run_private_pack_probe(
    url: &str,
    private_root: &Path,
    provider: &String,
    credentials: &(String, String),
    depth: Option<i32>,
    bare: bool,
) -> (String, Option<PathBuf>) {
    let probe_root = private_root.join(".cache").join(format!("gitsync-pack-probe-{}", Uuid::new_v4()));
    if let Err(error) = fs::create_dir_all(probe_root.parent().unwrap_or(private_root)) {
        return (format!("Private pack probe skipped: cannot create private cache directory {}: {}", probe_root.display(), error), None);
    }

    let mut builder = git2::build::RepoBuilder::new();
    let mut fetch_options = FetchOptions::new();
    fetch_options.update_fetchhead(true);

    // Keep the private probe's indexing callback behavior aligned with the
    // real clone.  The previous probe had no transfer_progress callback,
    // so it was not a fully controlled filesystem A/B comparison.
    let mut probe_callbacks = get_default_callbacks(Some(provider), Some(credentials));
    probe_callbacks.sideband_progress(|_| true);
    let probe_progress_path = probe_root.clone();
    let probe_last_progress = AtomicI32::new(-1);
    probe_callbacks.transfer_progress(move |stats| {
        let total = stats.total_objects() as i32;
        let indexed = stats.indexed_objects() as i32;
        let progress = if total > 0 { (indexed * 100) / total } else { 0 };
        if probe_last_progress.swap(progress, Ordering::Relaxed) != progress {
            let _ = clone_pack_diagnostics(&probe_progress_path);
        }
        true
    });
    fetch_options.remote_callbacks(probe_callbacks);
    fetch_options.prune(git2::FetchPrune::On);
    if let Some(depth) = depth {
        fetch_options.depth(depth);
    }
    builder.fetch_options(fetch_options);
    if bare {
        builder.bare(true);
    }

    let result = if bare {
        builder.clone(url, &probe_root.join(".git"))
    } else {
        builder.clone(url, &probe_root)
    };

    let (report, reference_path) = match result {
        Ok(_) => {
            let pack_dir = probe_root.join(".git").join("objects").join("pack");
            let reference_path = private_root
                .join(".cache")
                .join(format!("gitsync-pack-reference-{}.pack", Uuid::new_v4()));
            let saved_reference = fs::read_dir(&pack_dir)
                .ok()
                .and_then(|entries| entries.flatten().find(|entry| {
                    entry.path().extension().is_some_and(|ext| ext == "pack")
                }))
                .and_then(|entry| {
                    let source_pack = entry.path();
                    let source_idx = source_pack.with_extension("idx");
                    let target_idx = reference_path.with_extension("idx");
                    if !source_idx.is_file() || fs::copy(&source_idx, &target_idx).is_err() {
                        return None;
                    }
                    fs::copy(&source_pack, &reference_path).ok()?;
                    Some(reference_path.clone())
                });
            let reference_note = saved_reference
                .as_ref()
                .map(|path| format!("\nreference_pack_saved={}", path.display()))
                .unwrap_or_else(|| "\nreference_pack_saved=false".to_string());
            (
                format!(
                    "Private pack probe SUCCESS: destination={} (app-private HOME){}\n{}",
                    probe_root.display(),
                    reference_note,
                    clone_pack_diagnostics(&probe_root)
                ),
                saved_reference,
            )
        }
        Err(error) => (
            format!(
                "Private pack probe FAILED: destination={} error={}\n{}",
                probe_root.display(),
                error,
                clone_pack_diagnostics(&probe_root)
            ),
            None,
        ),
    };
    let _ = fs::remove_dir_all(&probe_root);
    (report, reference_path)
}

pub async fn clone_repository(
    url: String,
    path_string: String,
    provider: String,
    credentials: (String, String),
    author: (String, String),
    depth: Option<i32>,
    bare: bool,
    clone_task_callback: impl Fn(String) -> DartFnFuture<()> + Send + Sync + 'static,
    clone_progress_callback: impl Fn(i32) -> DartFnFuture<()> + Send + Sync + 'static,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let clone_task_callback = Arc::new(clone_task_callback);
    let clone_progress_callback = Arc::new(clone_progress_callback);
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::Clone,
        "Cloning Repo".to_string(),
    );

    let mut builder = git2::build::RepoBuilder::new();
    let mut callbacks = get_default_callbacks(Some(&provider), Some(&credentials));

    callbacks.sideband_progress(move |data| {
        if let Ok(text) = std::str::from_utf8(data) {
            let text = text.to_string();
            let callback = Arc::clone(&clone_task_callback);
            flutter_rust_bridge::spawn(async move {
                callback(text).await;
            });
        }
        true
    });

    let pack_reference_path = Arc::new(Mutex::new(None::<PathBuf>));
    let pack_reference_checked = Arc::new(AtomicBool::new(false));
    let last_progress = Arc::new(AtomicI32::new(-1));
    let diagnostic_path = PathBuf::from(path_string.as_str());
    let diagnostic_log_callback = Arc::clone(&log_callback);
    let comparison_reference = Arc::clone(&pack_reference_path);
    let comparison_checked = Arc::clone(&pack_reference_checked);
    #[cfg(debug_assertions)]
    let live_snapshot_root = env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| diagnostic_path.clone())
        .join(".cache")
        .join("gitsync-live-pack-snapshots")
        .join(Uuid::new_v4().to_string());
    #[cfg(debug_assertions)]
    let callback_snapshot_root = live_snapshot_root.clone();
    #[cfg(debug_assertions)]
    let latest_live_snapshot = Arc::new(Mutex::new(None::<PathBuf>));
    #[cfg(debug_assertions)]
    let callback_latest_live_snapshot = Arc::clone(&latest_live_snapshot);
    callbacks.transfer_progress(move |stats| {
        let total = stats.total_objects() as i32;
        let received = stats.indexed_objects() as i32;
        let progress = if total > 0 {
            (received * 100) / total
        } else {
            0
        };
        let prev = last_progress.swap(progress, Ordering::Relaxed);
        if prev != progress {
            let callback = Arc::clone(&clone_progress_callback);
            flutter_rust_bridge::spawn(async move {
                callback(progress).await;
            });

            // Capture the pack directory while libgit2 is still indexing it.
            // On clone failure libgit2 may remove the temporary pack before the
            // outer error handler can inspect the directory.
            let mut snapshot = clone_pack_diagnostics(&diagnostic_path);
            snapshot.push_str(&format!("transfer_progress_bytes={} received_objects={} indexed_objects={} total_objects={}\n", stats.received_bytes(), stats.received_objects(), stats.indexed_objects(), stats.total_objects()));
            #[cfg(debug_assertions)] {
                let snapshot_report =
                    snapshot_live_pack(&diagnostic_path, &callback_snapshot_root, progress);
                if let Some(saved_path) = snapshot_report
                    .strip_prefix("live_pack_snapshot=")
                    .and_then(|value| value.split_whitespace().next())
                    .map(PathBuf::from)
                    .filter(|candidate| candidate.is_file())
                {
                    if let Ok(mut slot) = callback_latest_live_snapshot.lock() {
                        *slot = Some(saved_path);
                    }
                }
                snapshot.push_str(&snapshot_report);
                snapshot.push('\n');
            }
            if !comparison_checked.swap(true, Ordering::Relaxed) {
                if let Some(reference) = comparison_reference.lock().ok().and_then(|guard| guard.clone()) {
                    snapshot.push_str(&compare_pack_prefix_with_reference(&diagnostic_path, &reference));
                    snapshot.push('\n');
                } else {
                    snapshot.push_str("pack_reference_compare=unavailable\n");
                }
            }
            let log = Arc::clone(&diagnostic_log_callback);
            let indexed = stats.indexed_objects();
            let received_objects = stats.received_objects();
            let local_objects = stats.local_objects();
            let total_objects = stats.total_objects();
            flutter_rust_bridge::spawn(async move {
                log(
                    LogType::Clone,
                    format!(
                        "Pack progress snapshot: indexed={} received={} local={} total={}\n{}",
                        indexed, received_objects, local_objects, total_objects, snapshot
                    ),
                )
                .await;
            });
        }
        true
    });

    let mut fo = FetchOptions::new();
    fo.update_fetchhead(true);
    fo.remote_callbacks(callbacks);
    fo.prune(git2::FetchPrune::On);
    if let Some(d) = depth {
        fo.depth(d);
    }

    builder.fetch_options(fo);

    // libgit2 does not expose a runtime switch to disable packfile mmap.
    // Keep its default mmap configuration unchanged; the destination filesystem
    // remains the variable under investigation.
    _log(
        Arc::clone(&log_callback),
        LogType::Clone,
        "libgit2 packfile mmap: default configuration (no runtime disable API)".to_string(),
    );
    
    // In debug builds, first run the same fetch into HOME (the app-private Git home
    // configured by init). This avoids requiring the user to select /data/user/0
    // in the document picker and gives us an internal-vs-shared-storage comparison.
    #[cfg(debug_assertions)]
    {
        match env::var("HOME") {
            Ok(home) => {
                let private_root = PathBuf::from(home);
                let destination = Path::new(path_string.as_str());
                if destination.starts_with(&private_root) {
                    _log(
                        Arc::clone(&log_callback),
                        LogType::Clone,
                        format!("Private pack probe skipped: selected destination is already under HOME ({})", private_root.display()),
                    );
                } else {
                    let (report, reference_path) = run_private_pack_probe(
                        url.as_str(),
                        &private_root,
                        &provider,
                        &credentials,
                        depth,
                        bare,
                    );
                    if let Some(reference) = reference_path.as_ref() {
                        let shared_parent = destination.parent().unwrap_or(destination);
                        let read_probe = probe_pack_reads_on_filesystems(
                            reference,
                            &private_root,
                            shared_parent,
                        );
                        _log(Arc::clone(&log_callback), LogType::Clone, read_probe);
                    } else {
                        _log(
                            Arc::clone(&log_callback),
                            LogType::Clone,
                            "pack_read_probe=skipped (private reference pack or index unavailable)".to_string(),
                        );
                    }
                    if let Ok(mut slot) = pack_reference_path.lock() {
                        *slot = reference_path;
                    }
                    _log(Arc::clone(&log_callback), LogType::Clone, report);
                }
            }
            Err(error) => _log(
                Arc::clone(&log_callback),
                LogType::Clone,
                format!("Private pack probe skipped: HOME is unavailable: {}", error),
            ),
        }
    }

    // The real clone still targets the user-selected directory.
    let path = Path::new(path_string.as_str());

    let clone_result = if bare {
        builder.bare(true);
        let git_dir = path.join(".git");
        builder.clone(url.as_str(), &git_dir)
    } else {
        builder.clone(url.as_str(), path)
    };

    let repo = match clone_result {
        Ok(repo) => repo,
        Err(error) => {
            let mut diagnostics = clone_pack_diagnostics(path);
            #[cfg(debug_assertions)] {
                let snapshot_report = snapshot_live_pack(path, &live_snapshot_root, -1);
                let current_snapshot = snapshot_report
                    .strip_prefix("live_pack_snapshot=")
                    .and_then(|value| value.split_whitespace().next())
                    .map(PathBuf::from)
                    .filter(|candidate| candidate.is_file());
                let saved_snapshot = current_snapshot.or_else(|| {
                    latest_live_snapshot
                        .lock()
                        .ok()
                        .and_then(|slot| slot.clone())
                        .filter(|candidate| candidate.is_file())
                });
                diagnostics.push_str(&format!("failure_snapshot_report={}\n", snapshot_report));
                if let Some(saved) = saved_snapshot {
                    diagnostics.push_str(&format!("failure_snapshot_reused={}\n", saved.display()));
                    diagnostics.push_str(&inspect_pack_io(&saved));
                    diagnostics.push('\n');
                    diagnostics.push_str(&replay_saved_pack_indexer(
                        &saved,
                        &live_snapshot_root,
                        path.parent().unwrap_or(path),
                    ));
                    diagnostics.push('\n');
                } else {
                    diagnostics.push_str("failure_snapshot_unavailable=no live snapshot survived\n");
                }
            }
            if let Ok(slot) = pack_reference_path.lock() {
                if let Some(reference) = slot.as_ref() {
                    let _ = fs::remove_file(reference);
                }
            }
            _log(
                Arc::clone(&log_callback),
                LogType::Clone,
                format!("Clone failed: {}\n{}", error, diagnostics),
            );
            return Err(error);
        }
    };

    if let Ok(slot) = pack_reference_path.lock() {
        if let Some(reference) = slot.as_ref() {
            let _ = fs::remove_file(reference);
        }
    }

    set_author(&repo, &author);
    let _ = repo.cleanup_state();

    if !bare {
        let mut remote = repo.find_remote("origin")?;
        let callbacks = get_default_callbacks(Some(&provider), Some(&credentials));
        let mut fo2 = FetchOptions::new();
        fo2.update_fetchhead(true);
        fo2.remote_callbacks(callbacks);
        let _ = remote.fetch::<&str>(&[], Some(&mut fo2), None);

        _log(
            Arc::clone(&log_callback),
            LogType::Clone,
            "Repository cloned successfully".to_string(),
        );

        swl!(swl!(repo.submodules())?.iter_mut().try_for_each(|sm| {
        let sm_name = sm.name().unwrap_or("unknown").to_string();

        _log(
            Arc::clone(&log_callback),
            LogType::Clone,
            format!("Processing submodule: {}", sm_name),
        );

        let mut options = SubmoduleUpdateOptions::new();
        let mut fetch_opts = FetchOptions::new();
        fetch_opts.remote_callbacks(get_default_callbacks(Some(&provider), Some(&credentials)));
        fetch_opts.prune(git2::FetchPrune::On);
        options.fetch(fetch_opts);
        options.allow_fetch(true);

        swl!(sm.init(true))?;
        swl!(sm.update(true, Some(&mut options)))?;

        let sm_repo_result = sm.open();
        if let Ok(sm_repo) = sm_repo_result {
            if let Ok(head) = sm_repo.head() {
                if let Some(target_commit_id) = head.target() {
                    _log(
                        Arc::clone(&log_callback),
                        LogType::Clone,
                        format!("Submodule {} is at commit: {}", sm_name, target_commit_id),
                    );

                    let mut found_branch = false;

                    // Try to find a local branch that contains this commit
                    if let Ok(branches) = sm_repo.branches(Some(BranchType::Local)) {
                        for branch_result in branches {
                            if let Ok((branch, _)) = branch_result {
                                let branch_name_opt = branch.name().ok().flatten().map(|s| s.to_string());
                                if let Some(branch_name) = branch_name_opt {
                                    let branch_ref = branch.into_reference();

                                    if let Ok(branch_commit) = branch_ref.peel_to_commit() {
                                        if branch_commit.id() == target_commit_id {
                                            // Checkout the branch
                                            let branch_ref_name = format!("refs/heads/{}", branch_name);
                                            if let Ok(branch_ref) = sm_repo.find_reference(&branch_ref_name) {
                                                if let Ok(tree) = branch_ref.peel_to_tree() {
                                                    let _ = sm_repo.checkout_tree(
                                                        tree.as_object(),
                                                        Some(git2::build::CheckoutBuilder::new().force())
                                                    );
                                                    let _ = sm_repo.set_head(&branch_ref_name);

                                                    _log(
                                                        Arc::clone(&log_callback),
                                                        LogType::Clone,
                                                        format!("Successfully checked out branch '{}' in submodule {}", branch_name, sm_name),
                                                    );
                                                    found_branch = true;
                                                    break;
                                                }
                                            }
                                        } else {
                                            // Check if target commit is reachable from this branch
                                            if let Ok(mut revwalk) = sm_repo.revwalk() {
                                                revwalk.push(branch_commit.id()).ok();
                                                revwalk.set_sorting(git2::Sort::TIME).ok();

                                                for commit_id in revwalk.take(100) {
                                                    if let Ok(commit_id) = commit_id {
                                                        if commit_id == target_commit_id {
                                                            let branch_ref_name = format!("refs/heads/{}", branch_name);
                                                            if let Ok(branch_ref) = sm_repo.find_reference(&branch_ref_name) {
                                                                if let Ok(tree) = branch_ref.peel_to_tree() {
                                                                    let _ = sm_repo.checkout_tree(
                                                                        tree.as_object(),
                                                                        Some(git2::build::CheckoutBuilder::new().force())
                                                                    );
                                                                    let _ = sm_repo.set_head(&branch_ref_name);

                                                                    _log(
                                                                        Arc::clone(&log_callback),
                                                                        LogType::Clone,
                                                                        format!("Found branch '{}' containing commit, checked out in submodule {}", branch_name, sm_name),
                                                                    );
                                                                    found_branch = true;
                                                                    break;
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                                if found_branch { break; }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if !found_branch {
                        if let Ok(branches) = sm_repo.branches(Some(BranchType::Remote)) {
                            for branch_result in branches {
                                if let Ok((branch, _)) = branch_result {
                                    let branch_name_opt = branch.name().ok().flatten().map(|s| s.to_string());
                                    if let Some(remote_branch_name) = branch_name_opt {
                                        let branch_ref = branch.into_reference();

                                        // Check if this remote branch contains our target commit
                                        if let Ok(branch_commit) = branch_ref.peel_to_commit() {
                                            if branch_commit.id() == target_commit_id {
                                                let local_branch_name = if let Some(slash_pos) = remote_branch_name.find('/') {
                                                    &remote_branch_name[slash_pos + 1..]
                                                } else {
                                                    &remote_branch_name
                                                };

                                                if let Ok(target_commit) = sm_repo.find_commit(target_commit_id) {
                                                    if let Ok(_local_branch) = sm_repo.branch(local_branch_name, &target_commit, false) {
                                                        if let Ok(mut config) = sm_repo.config() {
                                                            let _ = config.set_str(
                                                                &format!("branch.{}.remote", local_branch_name),
                                                                "origin"
                                                            );
                                                            let _ = config.set_str(
                                                                &format!("branch.{}.merge", local_branch_name),
                                                                &format!("refs/heads/{}", local_branch_name)
                                                            );
                                                        }

                                                        // Checkout the new local branch
                                                        let branch_ref_name = format!("refs/heads/{}", local_branch_name);
                                                        if let Ok(tree) = target_commit.tree() {
                                                            let _ = sm_repo.checkout_tree(
                                                                tree.as_object(),
                                                                Some(git2::build::CheckoutBuilder::new().force())
                                                            );
                                                            let _ = sm_repo.set_head(&branch_ref_name);

                                                            _log(
                                                                Arc::clone(&log_callback),
                                                                LogType::Clone,
                                                                format!("Created and checked out local branch '{}' from '{}' in submodule {}", local_branch_name, remote_branch_name, sm_name),
                                                            );
                                                            found_branch = true;
                                                            break;
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if !found_branch {
                        _log(
                            Arc::clone(&log_callback),
                            LogType::Clone,
                            format!("No branch found containing commit in submodule {}, staying in detached HEAD", sm_name),
                        );
                    }
                }
            }
        }

        Ok::<(), git2::Error>(())
    }))?;

        set_author(&repo, &author);
        let _ = repo.cleanup_state();

        _log(
            Arc::clone(&log_callback),
            LogType::Clone,
            "Submodules updated successfully".to_string(),
        );
    } // !bare

    Ok(())
}

pub async fn untrack_all(
    path_string: &String,
    file_paths: Option<Vec<String>>,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::Stage,
        "Getting local directory".to_string(),
    );

    let repo = swl!(Repository::open(path_string))?;
    let mut index = swl!(repo.index())?;

    let mut paths_to_remove: Vec<String> = if let Some(ref paths) = file_paths {
        paths.clone()
    } else {
        Vec::new()
    };

    if file_paths.is_none() {
        if let Ok(contents) = fs::read_to_string(format!("{}/.gitignore", path_string)) {
            for line in contents.lines() {
                let trimmed = line.trim();
                if !trimmed.is_empty() && !trimmed.starts_with('#') {
                    paths_to_remove.push(trimmed.to_string());
                }
            }
        }

        if let Ok(contents) = fs::read_to_string(format!("{}/.git/info/exclude", path_string)) {
            for line in contents.lines() {
                let trimmed = line.trim();
                if !trimmed.is_empty() && !trimmed.starts_with('#') {
                    paths_to_remove.push(trimmed.to_string());
                }
            }
        }
    }

    for path in paths_to_remove {
        swl!(index.remove_path(&PathBuf::from(path)))?;
    }

    swl!(index.write())?;
    if !index.has_conflicts() {
        swl!(index.write_tree())?;
    }

    _log(
        Arc::clone(&log_callback),
        LogType::Stage,
        "Untracked all!".to_string(),
    );

    Ok(())
}

pub async fn get_file_diff(
    path_string: &String,
    file_path: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<Diff, git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::FileDiff,
        "Opening repository".to_string(),
    );

    // Open the repository
    let repo = Repository::open(path_string)?;

    _log(
        Arc::clone(&log_callback),
        LogType::FileDiff,
        "Preparing diff options".to_string(),
    );

    let mut diff_opts = DiffOptions::new();
    diff_opts.pathspec(file_path);

    let mut file_diff = Diff::default();

    _log(
        Arc::clone(&log_callback),
        LogType::FileDiff,
        "Preparing revision walk".to_string(),
    );

    let mut revwalk = repo.revwalk()?;
    revwalk.push_head()?;
    revwalk.set_sorting(git2::Sort::TIME | git2::Sort::REVERSE)?;

    _log(
        Arc::clone(&log_callback),
        LogType::FileDiff,
        "Starting commit traversal".to_string(),
    );

    for commit_oid in revwalk {
        let commit_oid = commit_oid?;
        let commit = repo.find_commit(commit_oid)?;

        _log(
            Arc::clone(&log_callback),
            LogType::FileDiff,
            format!("Processing commit: {}", commit.id()),
        );

        let diff = if commit.parent_count() > 0 {
            let parent = commit.parent(0)?;
            repo.diff_tree_to_tree(
                Some(&parent.tree()?),
                Some(&commit.tree()?),
                Some(&mut diff_opts),
            )?
        } else {
            repo.diff_tree_to_tree(None, Some(&commit.tree()?), Some(&mut diff_opts))?
        };
        _log(
            Arc::clone(&log_callback),
            LogType::FileDiff,
            format!("Number of deltas: {}", diff.deltas().count()),
        );

        for delta in diff.deltas() {
            _log(
                Arc::clone(&log_callback),
                LogType::FileDiff,
                format!(
                    "Found file: {}",
                    delta
                        .new_file()
                        .path()
                        .and_then(|p| p.to_str())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| "Unknown".to_string())
                ),
            );
            if delta.new_file().path().map(|p| p.to_str()) == Some(Some(file_path)) {
                _log(
                    Arc::clone(&log_callback),
                    LogType::FileDiff,
                    format!("Found changes in file: {}", file_path),
                );

                let commit_hash = commit.id().to_string();
                let commit_timestamp = commit.time().seconds() * 1000;
                let commit_msg = commit.message().unwrap();
                let commit_identifier = format!(
                    "{}======={}======={}",
                    commit_timestamp, commit_hash, commit_msg
                );
                let mut commit_diff_parts = HashMap::new();

                let mut insertions = 0;
                let mut deletions = 0;

                let insertion_marker: &str = "+++++insertion+++++";
                let deletion_marker: &str = "-----deletion-----";

                diff.print(git2::DiffFormat::Patch, |_delta, hunk, line| {
                    let line_content = String::from_utf8_lossy(line.content()).to_string();

                    let hunk_header = hunk
                        .map(|h| String::from_utf8_lossy(h.header()).to_string())
                        .unwrap_or_else(|| "none".to_string());

                    match line.origin() {
                        '+' => {
                            insertions += 1;
                            commit_diff_parts
                                .entry(hunk_header.clone())
                                .and_modify(|existing_content| {
                                    *existing_content = format!(
                                        "{}{}{}",
                                        existing_content, insertion_marker, line_content
                                    );
                                })
                                .or_insert_with(|| format!("{}{}", insertion_marker, line_content));
                        }
                        '-' => {
                            deletions += 1;
                            commit_diff_parts
                                .entry(hunk_header.clone())
                                .and_modify(|existing_content| {
                                    *existing_content = format!(
                                        "{}{}{}",
                                        existing_content, deletion_marker, line_content
                                    );
                                })
                                .or_insert_with(|| format!("{}{}", deletion_marker, line_content));
                        }
                        ' ' => {
                            commit_diff_parts
                                .entry(hunk_header.clone())
                                .and_modify(|existing_content| {
                                    *existing_content =
                                        format!("{}{}", existing_content, line_content);
                                })
                                .or_insert_with(|| line_content.clone());
                        }
                        _ => {
                            _log(
                                Arc::clone(&log_callback),
                                LogType::FileDiff,
                                format!("Unhandled diff line origin: {}", line.origin()),
                            );
                        }
                    }

                    true
                })?;

                _log(
                    Arc::clone(&log_callback),
                    LogType::FileDiff,
                    format!(
                        "Commit {} - Insertions: {}, Deletions: {}",
                        commit_hash, insertions, deletions
                    ),
                );

                file_diff.insertions += insertions;
                file_diff.deletions += deletions;
                if !commit_diff_parts.is_empty() {
                    file_diff
                        .diff_parts
                        .insert(commit_identifier, commit_diff_parts);
                }
            }
        }
    }

    _log(
        Arc::clone(&log_callback),
        LogType::FileDiff,
        format!(
            "File history complete - Total Insertions: {}, Total Deletions: {}",
            file_diff.insertions, file_diff.deletions
        ),
    );

    Ok(file_diff)
}

pub async fn get_commit_diff(
    path_string: &String,
    start_ref: &String,
    end_ref: &Option<String>,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<Diff, git2::Error> {
    let log_callback = Arc::new(log);

    let insertion_marker: &str = "+++++insertion+++++";
    let deletion_marker: &str = "-----deletion-----";

    _log(
        Arc::clone(&log_callback),
        LogType::CommitDiff,
        "Getting local directory".to_string(),
    );

    let repo = swl!(Repository::open(path_string))?;

    let tree1 = swl!(repo.revparse_single(start_ref)?.peel_to_commit()?.tree())?;
    let tree2 = match end_ref {
        Some(end) => swl!(repo.revparse_single(end)?.peel_to_commit()?.tree())?,
        None => {
            let tree_builder = swl!(repo.treebuilder(None))?;
            let empty_tree_oid = swl!(tree_builder.write())?;
            swl!(repo.find_tree(empty_tree_oid))?
        }
    };

    let mut diff_opts = DiffOptions::new();

    let diff = swl!(repo.diff_tree_to_tree(Some(&tree2), Some(&tree1), Some(&mut diff_opts)))?;

    _log(
        Arc::clone(&log_callback),
        LogType::CommitDiff,
        "Getting diff stats".to_string(),
    );

    let diff_stats = swl!(diff.stats())?;

    _log(
        Arc::clone(&log_callback),
        LogType::CommitDiff,
        "Getting diff hunks".to_string(),
    );

    let diff_parts: Arc<Mutex<HashMap<String, HashMap<String, String>>>> =
        Arc::new(Mutex::new(HashMap::new()));
    swl!(diff.foreach(
        &mut |delta: git2::DiffDelta, _: f32| -> bool {
            let old_path = delta
                .old_file()
                .path()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "Unknown".to_string());
            let new_path = delta
                .new_file()
                .path()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "Unknown".to_string());

            let file_key = if old_path == new_path {
                new_path
            } else {
                format!("{}=>{}", old_path, new_path)
            };

            use git2::Delta;
            match delta.status() {
                Delta::Added | Delta::Copied | Delta::Renamed => {
                    let mut parts = diff_parts.lock().unwrap();
                    parts.entry(file_key).or_default();
                }
                _ => {}
            }

            true
        },
        None,
        Some(&mut |_: git2::DiffDelta, _: git2::DiffHunk| -> bool { true }),
        Some(&mut |delta: git2::DiffDelta,
                   hunk: Option<git2::DiffHunk>,
                   line: git2::DiffLine|
         -> bool {
            let old_file_path = delta
                .old_file()
                .path()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "Unknown".to_string());
            let new_file_path = delta
                .new_file()
                .path()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "Unknown".to_string());

            let mut hunk_header = "none".to_string();

            if let Some(hunk) = hunk {
                if !hunk.header().is_empty() {
                    hunk_header = String::from_utf8_lossy(hunk.header()).to_string();
                }
            }

            let file_path_key = if old_file_path == new_file_path {
                new_file_path
            } else {
                format!("{}=>{}", old_file_path, new_file_path)
            };

            let line_text = String::from_utf8_lossy(line.content()).to_string();

            let mut parts = diff_parts.lock().unwrap();
            match line.origin() {
                '+' => {
                    parts
                        .entry(file_path_key.clone())
                        .or_default()
                        .entry(hunk_header.clone())
                        .and_modify(|existing_content| {
                            *existing_content = format!(
                                "{}{}",
                                existing_content,
                                format!("{}{}", &insertion_marker, line_text).to_string()
                            );
                        })
                        .or_insert_with(|| {
                            format!("{}{}", &insertion_marker, line_text).to_string()
                        });
                }
                '-' => {
                    parts
                        .entry(file_path_key.clone())
                        .or_default()
                        .entry(hunk_header.clone())
                        .and_modify(|existing_content| {
                            *existing_content = format!(
                                "{}{}",
                                existing_content,
                                format!("{}{}", &deletion_marker, line_text).to_string()
                            );
                        })
                        .or_insert_with(|| {
                            format!("{}{}", &deletion_marker, line_text).to_string()
                        });
                }
                '>' => {}
                '<' => {}
                '=' => {}
                'F' => {}
                'H' => {}
                'B' => {}
                ' ' => {
                    parts
                        .entry(file_path_key.clone())
                        .or_default()
                        .entry(hunk_header.clone())
                        .and_modify(|existing_content| {
                            *existing_content = format!(
                                "{}{}",
                                existing_content,
                                format!("{}", line_text).to_string()
                            );
                        })
                        .or_insert_with(|| format!("{}", line_text).to_string());
                }
                _ => {
                    _log(
                        Arc::clone(&log_callback),
                        LogType::CommitDiff,
                        format!("Other: {}", line.origin()),
                    );
                }
            }

            true
        })
    ))?;

    let diff_parts = diff_parts.lock().unwrap().clone();
    Ok(Diff {
        insertions: diff_stats.insertions() as i32,
        deletions: diff_stats.deletions() as i32,
        diff_parts: diff_parts,
    })
}

pub async fn get_workdir_file_diff(
    path_string: &String,
    file_path: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<WorkdirFileDiff, git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::WorkdirFileDiff,
        format!("Getting workdir diff for {}", file_path),
    );

    let repo = swl!(Repository::open(path_string))?;

    let head_tree = match repo.head() {
        Ok(head) => Some(swl!(head.peel_to_tree())?),
        Err(_) => None,
    };

    let mut diff_opts = DiffOptions::new();
    diff_opts.pathspec(file_path);

    let staged_lines: Arc<Mutex<Vec<(char, String)>>> = Arc::new(Mutex::new(Vec::new()));
    if let Ok(staged_diff) = repo.diff_tree_to_index(
        head_tree.as_ref(),
        Some(&repo.index()?),
        Some(&mut diff_opts),
    ) {
        let staged_lines_ref = Arc::clone(&staged_lines);
        let _ = staged_diff.foreach(
            &mut |_: git2::DiffDelta, _: f32| -> bool { true },
            None,
            Some(&mut |_: git2::DiffDelta, _: git2::DiffHunk| -> bool { true }),
            Some(&mut |_: git2::DiffDelta,
                       _: Option<git2::DiffHunk>,
                       line: git2::DiffLine|
             -> bool {
                let origin = line.origin();
                if origin == '+' || origin == '-' {
                    let content = String::from_utf8_lossy(line.content())
                        .trim_end_matches('\n')
                        .to_string();
                    staged_lines_ref.lock().unwrap().push((origin, content));
                }
                true
            }),
        );
    }
    let staged_entries = staged_lines.lock().unwrap().clone();

    let file_status = swl!(repo.status_file(Path::new(file_path)))?;
    if file_status.contains(git2::Status::WT_NEW) {
        let abs_path = Path::new(path_string).join(file_path);
        let content = match std::fs::read_to_string(&abs_path) {
            Ok(c) => c,
            Err(_) => String::new(),
        };
        let mut lines: Vec<WorkdirDiffLine> = Vec::new();
        for (i, line) in content.lines().enumerate() {
            let idx = i as i32;
            lines.push(WorkdirDiffLine {
                line_index: idx,
                origin: "+".to_string(),
                content: line.to_string(),
                old_lineno: -1,
                new_lineno: idx + 1,
                is_staged: false,
            });
        }
        let line_count = lines.len() as i32;
        return Ok(WorkdirFileDiff {
            file_path: file_path.clone(),
            insertions: line_count,
            deletions: 0,
            is_binary: false,
            lines,
        });
    }

    let mut diff_opts2 = DiffOptions::new();
    diff_opts2.pathspec(file_path);

    let diff =
        swl!(repo.diff_tree_to_workdir_with_index(head_tree.as_ref(), Some(&mut diff_opts2),))?;

    let diff_stats = swl!(diff.stats())?;
    let mut staged_bag: HashMap<(char, String), i32> = HashMap::new();
    for (origin, content) in &staged_entries {
        *staged_bag.entry((*origin, content.clone())).or_insert(0) += 1;
    }
    let staged_bag = Arc::new(Mutex::new(staged_bag));

    let is_binary = Arc::new(AtomicBool::new(false));
    let lines: Arc<Mutex<Vec<WorkdirDiffLine>>> = Arc::new(Mutex::new(Vec::new()));
    let line_index = Arc::new(AtomicI32::new(0));

    swl!(diff.foreach(
        &mut |delta: git2::DiffDelta, _: f32| -> bool {
            if delta.flags().is_binary() {
                is_binary.store(true, Ordering::SeqCst);
            }
            true
        },
        None,
        Some(&mut |_: git2::DiffDelta, hunk: git2::DiffHunk| -> bool {
            let header = String::from_utf8_lossy(hunk.header())
                .trim_end()
                .to_string();
            let idx = line_index.fetch_add(1, Ordering::SeqCst);
            lines.lock().unwrap().push(WorkdirDiffLine {
                line_index: idx,
                origin: "H".to_string(),
                content: header,
                old_lineno: -1,
                new_lineno: -1,
                is_staged: false,
            });
            true
        }),
        Some(
            &mut |_: git2::DiffDelta, _: Option<git2::DiffHunk>, line: git2::DiffLine| -> bool {
                let origin = match line.origin() {
                    '+' => "+".to_string(),
                    '-' => "-".to_string(),
                    ' ' => " ".to_string(),
                    _ => return true,
                };

                let content = String::from_utf8_lossy(line.content())
                    .trim_end_matches('\n')
                    .to_string();
                let idx = line_index.fetch_add(1, Ordering::SeqCst);

                let is_staged = if origin != " " {
                    let origin_char = origin.chars().next().unwrap_or(' ');
                    let key = (origin_char, content.clone());
                    let mut bag = staged_bag.lock().unwrap();
                    if let Some(count) = bag.get_mut(&key) {
                        if *count > 0 {
                            *count -= 1;
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                } else {
                    false
                };

                let mut lines_vec = lines.lock().unwrap();
                lines_vec.push(WorkdirDiffLine {
                    line_index: idx,
                    origin,
                    content,
                    old_lineno: line.old_lineno().map(|n| n as i32).unwrap_or(-1),
                    new_lineno: line.new_lineno().map(|n| n as i32).unwrap_or(-1),
                    is_staged,
                });

                true
            }
        )
    ))?;

    let lines = lines.lock().unwrap().drain(..).collect();

    _log(
        Arc::clone(&log_callback),
        LogType::WorkdirFileDiff,
        format!(
            "Workdir diff complete - {} insertions, {} deletions",
            diff_stats.insertions(),
            diff_stats.deletions()
        ),
    );

    Ok(WorkdirFileDiff {
        file_path: file_path.clone(),
        insertions: diff_stats.insertions() as i32,
        deletions: diff_stats.deletions() as i32,
        is_binary: is_binary.load(Ordering::SeqCst),
        lines,
    })
}

pub async fn stage_file_lines(
    path_string: &String,
    file_path: &String,
    selected_line_indices: Vec<i32>,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::StageFileLines,
        format!(
            "Staging {} selected lines for {}",
            selected_line_indices.len(),
            file_path
        ),
    );

    let repo = swl!(Repository::open(path_string))?;

    let head_tree = match repo.head() {
        Ok(head) => Some(swl!(head.peel_to_tree())?),
        Err(_) => None,
    };

    let mut diff_opts = DiffOptions::new();
    diff_opts.pathspec(file_path);
    let diff =
        swl!(repo.diff_tree_to_workdir_with_index(head_tree.as_ref(), Some(&mut diff_opts),))?;

    let selected_set: std::collections::HashSet<i32> = selected_line_indices.into_iter().collect();
    let diff_lines: Arc<Mutex<Vec<(i32, char, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let idx_counter = Arc::new(AtomicI32::new(0));

    swl!(diff.foreach(
        &mut |_: git2::DiffDelta, _: f32| -> bool { true },
        None,
        Some(&mut |_: git2::DiffDelta, _: git2::DiffHunk| -> bool { true }),
        Some(
            &mut |_: git2::DiffDelta, _: Option<git2::DiffHunk>, line: git2::DiffLine| -> bool {
                let origin = line.origin();
                if origin == '+' || origin == '-' || origin == ' ' {
                    let idx = idx_counter.fetch_add(1, Ordering::SeqCst);
                    let content = String::from_utf8_lossy(line.content()).to_string();
                    diff_lines.lock().unwrap().push((idx, origin, content));
                }
                true
            }
        )
    ))?;

    let diff_lines = diff_lines.lock().unwrap().clone();

    let mut staged_content = String::new();
    for (idx, origin, content) in &diff_lines {
        match origin {
            ' ' => staged_content.push_str(content),
            '-' => {
                if !selected_set.contains(idx) {
                    staged_content.push_str(content);
                }
            }
            '+' => {
                if selected_set.contains(idx) {
                    staged_content.push_str(content);
                }
            }
            _ => {}
        }
    }

    if diff_lines.is_empty() {
        return Ok(());
    }

    let mut index = swl!(repo.index())?;

    let file_path_bytes = file_path.as_bytes();
    let entry = match index.get_path(Path::new(file_path), 0) {
        Some(existing) => git2::IndexEntry {
            ctime: existing.ctime,
            mtime: existing.mtime,
            dev: existing.dev,
            ino: existing.ino,
            mode: existing.mode,
            uid: existing.uid,
            gid: existing.gid,
            file_size: staged_content.len() as u32,
            id: existing.id,
            flags: existing.flags,
            flags_extended: existing.flags_extended,
            path: file_path_bytes.to_vec(),
        },
        None => git2::IndexEntry {
            ctime: git2::IndexTime::new(0, 0),
            mtime: git2::IndexTime::new(0, 0),
            dev: 0,
            ino: 0,
            mode: 0o100644,
            uid: 0,
            gid: 0,
            file_size: staged_content.len() as u32,
            id: git2::Oid::ZERO_SHA1,
            flags: 0,
            flags_extended: 0,
            path: file_path_bytes.to_vec(),
        },
    };

    swl!(index.add_frombuffer(&entry, staged_content.as_bytes()))?;
    swl!(index.write())?;

    _log(
        Arc::clone(&log_callback),
        LogType::StageFileLines,
        format!("Partial staging complete for {}", file_path),
    );

    Ok(())
}

pub async fn get_recent_commits(
    path_string: &String,
    remote_name: &str,
    cached_diff_stats: HashMap<String, (i32, i32)>,
    skip: usize,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<Vec<Commit>, git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::RecentCommits,
        "Getting local directory".to_string(),
    );

    let repo = swl!(Repository::open(path_string))?;
    let branch_name = get_branch_name_priv(&repo);
    let mut local_oid: Option<git2::Oid> = None;
    let mut remote_oid: Option<git2::Oid> = None;

    let mut revwalk = swl!(repo.revwalk())?;

    if let Some(name) = branch_name {
        let local_branch = swl!(repo.find_branch(&name, BranchType::Local))?;
        local_oid = Some(swl!(local_branch
            .get()
            .target()
            .ok_or_else(|| git2::Error::from_str("Invalid local branch")))?);
        let remote_ref = format!("refs/remotes/{}/{}", remote_name, name);
        remote_oid = repo.refname_to_id(&remote_ref).ok();
        if let Some(local_oid) = local_oid {
            swl!(revwalk.push(local_oid))?;
        }
        if let Some(remote_oid) = remote_oid {
            swl!(revwalk.push(remote_oid))?;
        }
    } else {
        match revwalk.push_head() {
            Ok(_) => {}
            Err(_) => return Ok(Vec::new()),
        }
    }

    // Build unpulled/unpushed OID sets via bounded revwalks
    let mut unpulled_oids = std::collections::HashSet::new();
    let mut unpushed_oids = std::collections::HashSet::new();

    if let (Some(l_oid), Some(r_oid)) = (local_oid, remote_oid) {
        // Unpulled: commits reachable from remote but not from local
        let mut rw = swl!(repo.revwalk())?;
        if rw.push(r_oid).is_ok() {
            let _ = rw.hide(l_oid);
            for oid_result in rw.take(50) {
                if let Ok(oid) = oid_result {
                    unpulled_oids.insert(oid);
                }
            }
        }

        // Unpushed: commits reachable from local but not from remote
        let mut rw = swl!(repo.revwalk())?;
        if rw.push(l_oid).is_ok() {
            let _ = rw.hide(r_oid);
            for oid_result in rw.take(50) {
                if let Ok(oid) = oid_result {
                    unpushed_oids.insert(oid);
                }
            }
        }
    }

    swl!(revwalk.set_sorting(git2::Sort::TOPOLOGICAL | git2::Sort::TIME))?;

    let mut tag_map: std::collections::HashMap<git2::Oid, Vec<String>> =
        std::collections::HashMap::new();
    if let Ok(tag_names) = repo.tag_names(None) {
        for tag_name in tag_names.iter().filter_map(|name| name.ok().flatten()) {
            if let Ok(reference) = repo.find_reference(&format!("refs/tags/{}", tag_name)) {
                let target_oid = if let Ok(tag_obj) = reference.peel(git2::ObjectType::Commit) {
                    tag_obj.id()
                } else if let Some(oid) = reference.target() {
                    oid
                } else {
                    continue;
                };
                tag_map
                    .entry(target_oid)
                    .or_default()
                    .push(tag_name.to_string());
            }
        }
    }

    let mut commits: Vec<Commit> = Vec::new();

    for oid_result in revwalk.skip(skip).take(50) {
        let oid = match oid_result {
            Ok(id) => id,
            Err(_) => continue,
        };

        let commit = match repo.find_commit(oid) {
            Ok(c) => c,
            Err(_) => continue,
        };

        let author_username = commit.author().name().unwrap_or("<unknown>").to_string();
        let author_email = commit.author().email().unwrap_or("<unknown>").to_string();
        let time = commit.time().seconds();
        let message = commit
            .message()
            .unwrap_or("<no message>")
            .trim()
            .to_string();
        let reference = format!("{}", oid);

        let (additions, deletions) = cached_diff_stats.get(&reference).copied().unwrap_or((-1, -1));

        let unpulled = unpulled_oids.contains(&oid);
        let unpushed = unpushed_oids.contains(&oid);

        let tags = tag_map.get(&oid).cloned().unwrap_or_default();

        commits.push(Commit {
            timestamp: time,
            author_username,
            author_email,
            reference,
            commit_message: message,
            additions,
            deletions,
            unpushed,
            unpulled,
            tags,
        });
    }

    _log(
        Arc::clone(&log_callback),
        LogType::RecentCommits,
        format!("Retrieved {} recent commits", commits.len()),
    );

    Ok(commits)
}

pub async fn get_commit_diff_stats(
    path_string: &String,
    references: Vec<String>,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<Vec<String>, git2::Error> {
    let log_callback = Arc::new(log);
    let repo = swl!(Repository::open(path_string))?;

    let mut result = Vec::new();
    for reference in references {
        let oid = match repo.revparse_single(&reference) {
            Ok(obj) => match obj.peel_to_commit() {
                Ok(c) => c.id(),
                Err(_) => continue,
            },
            Err(_) => continue,
        };
        let commit = match repo.find_commit(oid) {
            Ok(c) => c,
            Err(_) => continue,
        };
        let parent = commit.parent(0).ok();
        let mut diff_opts = DiffOptions::new();
        let diff = match parent {
            Some(parent_commit) => repo.diff_tree_to_tree(
                Some(&swl!(parent_commit.tree())?),
                Some(&swl!(commit.tree())?),
                Some(&mut diff_opts),
            )?,
            None => swl!(repo.diff_tree_to_tree(
                None,
                Some(&swl!(commit.tree())?),
                Some(&mut diff_opts)
            ))?,
        };
        let (additions, deletions) = match diff.stats() {
            Ok(s) => (s.insertions() as i32, s.deletions() as i32),
            Err(_) => (0, 0),
        };
        result.push(format!("{}|{}|{}", reference, additions, deletions));
    }

    _log(
        Arc::clone(&log_callback),
        LogType::RecentCommits,
        format!("Computed diff stats for {} commits", result.len()),
    );

    Ok(result)
}

fn fast_forward(
    repo: &Repository,
    lb: &mut git2::Reference,
    rc: &git2::AnnotatedCommit,
    log_callback: &Arc<impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static>,
) -> Result<(), git2::Error> {
    _log(
        Arc::clone(&log_callback),
        LogType::PullFromRepo,
        "Fast forward".to_string(),
    );
    let name = match lb.name() {
        Ok(s) => s.to_string(),
        Err(_) => String::from_utf8_lossy(lb.name_bytes()).to_string(),
    };
    let msg = format!("Fast-Forward: Setting {} to id: {}", name, rc.id());

    _log(
        Arc::clone(&log_callback),
        LogType::PullFromRepo,
        msg.to_string(),
    );
    swl!(lb.set_target(rc.id(), &msg))?;
    swl!(repo.set_head(&name))?;
    swl!(repo.checkout_head(Some(
        git2::build::CheckoutBuilder::default()
            .allow_conflicts(true)
            .conflict_style_merge(true)
            .safe()
            .force(), // // For some reason the force is required to make the working directory actually get updated
                      // // I suspect we should be adding some logic to handle dirty working directory states
                      // // but this is just an example so maybe not.
                      // .force(),
    )))?;
    Ok(())
}

fn commit(
    repo: &Repository,
    update_ref: Option<&str>,
    author_committer: &Signature<'_>,
    message: &str,
    tree: &Tree<'_>,
    parents: &[&git2::Commit<'_>],
    commit_signing_credentials: Option<(String, String)>,
    log_callback: &Arc<impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static>,
) -> Result<git2::Oid, git2::Error> {
    let commit_id = if let Some((ref pass, ref key)) = commit_signing_credentials {
        _log(
            Arc::clone(&log_callback),
            LogType::Commit,
            "Signing commit".to_string(),
        );
        let buffer = swl!(repo.commit_create_buffer(
            &author_committer,
            &author_committer,
            message,
            &tree,
            parents,
        ))?;

        let commit = swl!(std::str::from_utf8(&buffer)
            .map_err(|_e| { git2::Error::from_str(&"utf8 conversion error".to_string()) }))?;

        let secret_key = swl!(PrivateKey::from_openssh(key.as_bytes())
            .map_err(|e| git2::Error::from_str(&e.to_string())))?;
        if !pass.is_empty() {
            swl!(secret_key
                .decrypt(pass.as_bytes())
                .map_err(|e| git2::Error::from_str(&e.to_string())))?;
        }
        _log(
            Arc::clone(&log_callback),
            LogType::Commit,
            "Committing".to_string(),
        );
        let sig = swl!(swl!(secret_key
            .sign("git", HashAlg::Sha256, &commit.as_bytes())
            .map_err(|e| git2::Error::from_str(&e.to_string())))?
        .to_pem(LineEnding::LF)
        .map_err(|e| git2::Error::from_str(&e.to_string())))?;

        let commit_id = swl!(repo.commit_signed(commit, &sig, None,))?;

        if let Ok(mut head) = repo.head() {
            swl!(head.set_target(commit_id, message))?;
        } else {
            let current_branch = get_branch_name_priv(&repo).unwrap_or_else(|| {
                // On unborn branch, read HEAD's symbolic target to get the intended branch name
                repo.find_reference("HEAD")
                    .ok()
                    .and_then(|r| r.symbolic_target().ok().flatten().map(|s| s.to_string()))
                    .and_then(|s| s.strip_prefix("refs/heads/").map(|s| s.to_string()))
                    .unwrap_or_else(|| "main".to_string())
            });

            swl!(repo.reference(
                &format!("refs/heads/{}", current_branch),
                commit_id,
                true,
                message,
            ))?;
        }

        commit_id
    } else {
        _log(
            Arc::clone(&log_callback),
            LogType::Commit,
            "Committing".to_string(),
        );
        swl!(repo.commit(
            update_ref,
            &author_committer,
            &author_committer,
            message,
            &tree,
            parents,
        ))?
    };

    Ok(commit_id.into())
}

pub async fn update_submodules(
    path_string: &str,
    provider: &String,
    credentials: &(String, String),
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::UpdateSubmodules,
        "Getting local directory".to_string(),
    );
    let repo = swl!(Repository::open(&path_string))?;

    _log(
        Arc::clone(&log_callback),
        LogType::UpdateSubmodules,
        "Getting local directory".to_string(),
    );

    tokio::task::block_in_place(|| {
        update_submodules_priv(&repo, &provider, &credentials, &log_callback)
    })
}

fn update_submodules_priv(
    repo: &Repository,
    provider: &String,
    credentials: &(String, String),
    log_callback: &Arc<impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static>,
) -> Result<(), git2::Error> {
    for mut submodule in swl!(repo.submodules())? {
        let name = submodule.name().unwrap_or("unknown").to_string();

        _log(
            Arc::clone(&log_callback),
            LogType::PullFromRepo,
            format!("Updating submodule: {}", name),
        );

        let callbacks = get_default_callbacks(Some(&provider), Some(&credentials));
        let mut fetch_options = FetchOptions::new();
        fetch_options.prune(git2::FetchPrune::On);
        fetch_options.update_fetchhead(true);
        fetch_options.remote_callbacks(callbacks);
        fetch_options.download_tags(git2::AutotagOption::All);

        let mut submodule_opts = git2::SubmoduleUpdateOptions::new();
        submodule_opts.fetch(fetch_options);

        if let Err(e) = submodule.update(true, Some(&mut submodule_opts)) {
            _log(
                Arc::clone(&log_callback),
                LogType::PullFromRepo,
                format!("Skipping submodule '{}': {}", name, e.message()),
            );
            continue;
        }

        if let Ok(sub_repo) = submodule.open() {
            swl!(sub_repo.checkout_head(Some(
                git2::build::CheckoutBuilder::default()
                    .allow_conflicts(true)
                    .conflict_style_merge(true)
                    .force(),
            )))?;
        }
    }
    Ok(())
}

pub async fn fetch_remote(
    path_string: &str,
    remote: &String,
    provider: &String,
    credentials: &(String, String),
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<Option<bool>, git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::FetchRemote,
        "Getting local directory".to_string(),
    );
    let repo = swl!(Repository::open(&path_string))?;

    _log(
        Arc::clone(&log_callback),
        LogType::FetchRemote,
        "Getting local directory".to_string(),
    );

    fetch_remote_priv(&repo, &remote, &provider, &credentials, &log_callback)
}

fn configure_network_timeouts(repo: &Repository) {
    if let Ok(mut config) = repo.config() {
        let _ = config.set_i32("http.lowSpeedLimit", 1000); // 1 KB/s minimum
        let _ = config.set_i32("http.lowSpeedTime", 30); // for 30 consecutive seconds
    }
}

struct StallDetector {
    last_bytes: AtomicU64,
    last_progress_time: Mutex<Instant>,
    stall_timeout_secs: u64,
    stalled: AtomicBool,
}

impl StallDetector {
    fn new(stall_timeout_secs: u64) -> Self {
        Self {
            last_bytes: AtomicU64::new(0),
            last_progress_time: Mutex::new(Instant::now()),
            stall_timeout_secs,
            stalled: AtomicBool::new(false),
        }
    }

    fn check(&self, received_bytes: u64) -> bool {
        let prev = self.last_bytes.swap(received_bytes, Ordering::Relaxed);
        if received_bytes > prev {
            *self.last_progress_time.lock().unwrap() = Instant::now();
            return true;
        }
        let elapsed = self.last_progress_time.lock().unwrap().elapsed().as_secs();
        if elapsed >= self.stall_timeout_secs {
            self.stalled.store(true, Ordering::Relaxed);
            return false; // abort
        }
        true
    }

    fn was_stalled(&self) -> bool {
        self.stalled.load(Ordering::Relaxed)
    }
}

fn fetch_remote_priv(
    repo: &Repository,
    remote: &String,
    provider: &String,
    credentials: &(String, String),
    log_callback: &Arc<impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static>,
) -> Result<Option<bool>, git2::Error> {
    let mut remote = swl!(repo.find_remote(&remote))?;
    configure_network_timeouts(repo);

    let stall_detector = Arc::new(StallDetector::new(30));
    let sd = Arc::clone(&stall_detector);

    let mut callbacks = get_default_callbacks(Some(&provider), Some(&credentials));
    callbacks.transfer_progress(move |stats| sd.check(stats.received_bytes() as u64));

    let mut fetch_options = FetchOptions::new();
    fetch_options.prune(git2::FetchPrune::On);
    fetch_options.update_fetchhead(true);
    fetch_options.remote_callbacks(callbacks);
    fetch_options.download_tags(git2::AutotagOption::All);

    _log(
        Arc::clone(&log_callback),
        LogType::PullFromRepo,
        "Fetching changes".to_string(),
    );
    match remote.fetch::<&str>(&[], Some(&mut fetch_options), None) {
        Ok(_) => Ok(Some(true)),
        Err(e) => {
            if stall_detector.was_stalled() {
                Err(git2::Error::from_str(
                    "network stall detected: transfer stalled",
                ))
            } else {
                Err(e)
            }
        }
    }
}

pub async fn pull_changes(
    path_string: &String,
    provider: &String,
    credentials: &(String, String),
    commit_signing_credentials: Option<(String, String)>,
    sync_callback: impl Fn() -> DartFnFuture<()> + Send + Sync + 'static,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<Option<bool>, git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::PullFromRepo,
        "Getting local directory".to_string(),
    );
    let repo = swl!(Repository::open(&path_string))?;

    _log(
        Arc::clone(&log_callback),
        LogType::PullFromRepo,
        "Getting local directory".to_string(),
    );

    let remote_name = repo
        .remotes()
        .ok()
        .and_then(|r| r.get(0).ok().flatten().map(|s| s.to_string()))
        .unwrap_or_else(|| "origin".to_string());

    tokio::task::block_in_place(|| {
        pull_changes_priv(
            &repo,
            &remote_name,
            &provider,
            &credentials,
            commit_signing_credentials,
            sync_callback,
            &log_callback,
        )
    })
}

fn pull_changes_priv(
    repo: &Repository,
    remote_name: &str,
    provider: &String,
    credentials: &(String, String),
    commit_signing_credentials: Option<(String, String)>,
    sync_callback: impl Fn() -> DartFnFuture<()> + Send + Sync + 'static,
    log_callback: &Arc<impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static>,
) -> Result<Option<bool>, git2::Error> {
    let result = match repo.head() {
        Ok(h) => Some(h),
        Err(e) => {
            if e.code() == git2::ErrorCode::UnbornBranch {
                None
            } else {
                return Err(e).map_err(|e| {
                    git2::Error::from_str(&format!("{} (at line {})", e.message(), line!()))
                });
            }
        }
    };

    if result.is_none() {
        return Ok(Some(false));
    }

    let head = result.unwrap();
    let resolved_head = swl!(head.resolve())?;
    let remote_branch = swl!(resolved_head
        .shorthand()
        .map_err(|_| git2::Error::from_str("Could not determine branch name")))?;

    let tracking_ref_name = format!("refs/remotes/{}/{}", remote_name, remote_branch);
    let tracking_ref = swl!(repo.find_reference(&tracking_ref_name))?;
    let fetch_commit = swl!(repo.reference_to_annotated_commit(&tracking_ref))?;
    let analysis = swl!(repo.merge_analysis(&[&fetch_commit]))?;

    if analysis.0.is_up_to_date() {
        _log(
            Arc::clone(&log_callback),
            LogType::PullFromRepo,
            "Already up to date".to_string(),
        );
        return Ok(Some(false));
    }

    flutter_rust_bridge::spawn(async move {
        sync_callback().await;
    });

    if analysis.0.is_fast_forward() {
        _log(
            Arc::clone(&log_callback),
            LogType::PullFromRepo,
            "Doing a fast forward".to_string(),
        );
        let refname = format!("refs/heads/{}", remote_branch);
        match repo.find_reference(&refname) {
            Ok(mut r) => {
                _log(
                    Arc::clone(&log_callback),
                    LogType::PullFromRepo,
                    "OK fast forward".to_string(),
                );
                if get_staged_file_paths_priv(&repo, &log_callback)?.is_empty()
                    && get_uncommitted_file_paths_priv(&repo, false, &log_callback)?.is_empty()
                {
                    swl!(fast_forward(&repo, &mut r, &fetch_commit, &log_callback))?;
                    swl!(update_submodules_priv(
                        &repo,
                        &provider,
                        &credentials,
                        &log_callback
                    ))?;
                } else {
                    _log(
                        Arc::clone(&log_callback),
                        LogType::PullFromRepo,
                        "Uncommitted changes exist!".to_string(),
                    );
                    return Ok(Some(false));
                }
                return Ok(Some(true));
            }
            Err(_) => {
                _log(
                    Arc::clone(&log_callback),
                    LogType::PullFromRepo,
                    "Err fast forward".to_string(),
                );
                swl!(repo.reference(
                    &refname,
                    fetch_commit.id(),
                    true,
                    &format!("Setting {} to {}", remote_branch, fetch_commit.id()),
                ))?;
                swl!(repo.set_head(&refname))?;
                swl!(repo.checkout_head(Some(
                    git2::build::CheckoutBuilder::default()
                        .allow_conflicts(true)
                        .conflict_style_merge(true)
                        .force(),
                )))?;
                swl!(update_submodules_priv(
                    &repo,
                    &provider,
                    &credentials,
                    &log_callback
                ))?;
                return Ok(Some(true));
            }
        };
    } else if analysis.0.is_normal() {
        _log(
            Arc::clone(&log_callback),
            LogType::PullFromRepo,
            "Pulling changes".to_string(),
        );
        if !get_staged_file_paths_priv(&repo, &log_callback)?.is_empty()
            || !get_uncommitted_file_paths_priv(&repo, false, &log_callback)?.is_empty()
        {
            _log(
                Arc::clone(&log_callback),
                LogType::PullFromRepo,
                "Uncommitted changes exist, skipping normal merge".to_string(),
            );
            return Ok(Some(false));
        }
        let head_commit = swl!(repo.reference_to_annotated_commit(&repo.head()?))?;
        _log(
            Arc::clone(&log_callback),
            LogType::PullFromRepo,
            "Normal merge".to_string(),
        );
        let local_tree = swl!(repo.find_commit(head_commit.id())?.tree())?;
        let remote_tree = swl!(repo.find_commit(fetch_commit.id())?.tree())?;
        let ancestor = swl!(swl!(
            repo.find_commit(swl!(repo.merge_base(head_commit.id(), fetch_commit.id()))?)
        )?
        .tree())?;
        let mut idx = swl!(repo.merge_trees(&ancestor, &local_tree, &remote_tree, None))?;

        if idx.has_conflicts() {
            _log(
                Arc::clone(&log_callback),
                LogType::PullFromRepo,
                "Merge conflicts detected".to_string(),
            );

            return Err(git2::Error::from_str(
                "Merge conflicts detected during pull. Push your local changes first to trigger the merge conflict UI, then resolve conflicts from there.",
            ));
        }
        let result_tree = swl!(repo.find_tree(swl!(idx.write_tree_to(&repo))?))?;
        let msg = format!("Merge: {} into {}", fetch_commit.id(), head_commit.id());
        let sig = swl!(repo.signature())?;
        let local_commit = swl!(repo.find_commit(head_commit.id()))?;
        let remote_commit = swl!(repo.find_commit(fetch_commit.id()))?;
        swl!(commit(
            &repo,
            Some("HEAD"),
            &sig,
            &msg,
            &result_tree,
            &[&local_commit, &remote_commit],
            commit_signing_credentials,
            &log_callback,
        ))?;
        swl!(repo.checkout_head(None))?;
        return Ok(Some(true));
    } else {
        return Ok(Some(false));
    }
}

pub async fn download_changes(
    path_string: &String,
    remote: &String,
    provider: &String,
    credentials: &(String, String),
    commit_signing_credentials: Option<(String, String)>,
    author: &(String, String),
    sync_callback: impl Fn() -> DartFnFuture<()> + Send + Sync + 'static,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<Option<bool>, git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::DownloadChanges,
        "Getting local directory".to_string(),
    );
    let repo = swl!(Repository::open(path_string))?;
    set_author(&repo, &author);
    swl!(repo.cleanup_state())?;

    swl!(fetch_remote_priv(
        &repo,
        &remote,
        &provider,
        &credentials,
        &log_callback
    ))?;

    match tokio::task::block_in_place(|| {
        pull_changes_priv(
            &repo,
            &remote,
            &provider,
            &credentials,
            commit_signing_credentials,
            sync_callback,
            &log_callback,
        )
    }) {
        Ok(Some(false)) => return Ok(Some(false)),
        Err(e) => return Err(e),
        _ => {}
    }

    Ok(Some(true))
}

pub async fn push_changes(
    path_string: &String,
    remote_name: &String,
    provider: &String,
    credentials: &(String, String),
    merge_conflict_callback: impl Fn() -> DartFnFuture<()> + Send + Sync + 'static,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<Option<bool>, git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::PushToRepo,
        "Getting local directory".to_string(),
    );
    let repo = swl!(Repository::open(&path_string))?;

    _log(
        Arc::clone(&log_callback),
        LogType::PushToRepo,
        "Getting local directory".to_string(),
    );

    push_changes_priv(
        &repo,
        &remote_name,
        &provider,
        &credentials,
        merge_conflict_callback,
        &log_callback,
    )
}

fn push_changes_priv(
    repo: &Repository,
    remote_name: &String,
    provider: &String,
    credentials: &(String, String),
    merge_conflict_callback: impl Fn() -> DartFnFuture<()> + Send + Sync + 'static,
    log_callback: &Arc<impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static>,
) -> Result<Option<bool>, git2::Error> {
    let mut remote = swl!(repo.find_remote(&remote_name))?;
    configure_network_timeouts(repo);
    let push_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

    let mut callbacks = get_default_callbacks(Some(&provider), Some(&credentials));
    let push_error_clone = Arc::clone(&push_error);
    callbacks.push_update_reference(move |refname, status| {
        if let Some(msg) = status {
            *push_error_clone.lock().unwrap() =
                Some(format!("Remote rejected {}: {}", refname, msg));
        }
        Ok(())
    });

    let mut push_options = PushOptions::new();
    push_options.remote_callbacks(callbacks);

    let result = match repo.head() {
        Ok(h) => Some(h),
        Err(e) => {
            if e.code() == git2::ErrorCode::UnbornBranch {
                None
            } else {
                return Err(e).map_err(|e| {
                    git2::Error::from_str(&format!("{} (at line {})", e.message(), line!()))
                });
            }
        }
    };

    if result.is_none() {
        return Ok(Some(false));
    }

    let git_dir = repo.path();
    let rebase_head_path = git_dir.join("rebase-merge").join("head-name");

    let refname = if rebase_head_path.exists() {
        let content =
            swl!(
                fs::read_to_string(&rebase_head_path).map_err(|err| git2::Error::from_str(
                    &format!("Failed to read rebase head-name file: {}", err)
                ))
            )?;

        content.trim().to_string()
    } else {
        let head = swl!(repo.head())?;
        if !head.is_branch() {
            return Err(git2::Error::from_str(
                "Cannot push: HEAD is detached. Please check out a branch first.",
            ));
        }
        let resolved_head = swl!(head.resolve())?;
        let branch_name = swl!(resolved_head
            .shorthand()
            .map_err(|_| git2::Error::from_str("Could not determine branch name")))?;

        format!("refs/heads/{}", branch_name)
    };

    _log(
        Arc::clone(&log_callback),
        LogType::PushToRepo,
        "Pushing changes".to_string(),
    );

    match remote.push(&[&refname], Some(&mut push_options)) {
        Ok(_) => {
            if let Some(err) = push_error.lock().unwrap().take() {
                _log(
                    Arc::clone(&log_callback),
                    LogType::PushToRepo,
                    format!("Push rejected by server: {}", err),
                );
                return Err(git2::Error::from_str(&err));
            }
            _log(
                Arc::clone(&log_callback),
                LogType::PushToRepo,
                "Push successful".to_string(),
            );
        }
        Err(e) if e.code() == ErrorCode::NotFastForward => {
            _log(
                Arc::clone(&log_callback),
                LogType::PushToRepo,
                "Attempting rebase on REJECTED_NONFASTFORWARD".to_string(),
            );

            let head = swl!(repo.head())?;
            if !head.is_branch() {
                return Err(git2::Error::from_str(
                    "Cannot push: HEAD is detached. Please check out a branch first.",
                ));
            }
            let branch_name = swl!(head
                .shorthand()
                .map_err(|_| git2::Error::from_str("Invalid branch")))?;

            let remote_branch_ref = format!("refs/remotes/{}/{}", remote_name, branch_name);

            _log(
                Arc::clone(&log_callback),
                LogType::PushToRepo,
                "Attempting rebase on REJECTED_NONFASTFORWARD2".to_string(),
            );

            if repo.state() == RepositoryState::Rebase
                || repo.state() == RepositoryState::RebaseMerge
            {
                let mut rebase = swl!(repo.open_rebase(None))?;
                while let Some(op) = rebase.next() {
                    let commit_id = swl!(op)?.id();
                    let commit = swl!(repo.find_commit(commit_id))?;
                    swl!(rebase.commit(None, &commit.author(), None))?;
                }
                match rebase.finish(None) {
                    Ok(_) => {
                        return Ok(Some(true));
                    }
                    Err(e)
                        if e.code() == ErrorCode::Modified || e.code() == ErrorCode::Unmerged =>
                    {
                        swl!(rebase.abort())?;
                    }
                    Err(e) => {
                        _log(
                            Arc::clone(&log_callback),
                            LogType::PushToRepo,
                            format!("{:?}", e.code()),
                        );
                        _log(
                            Arc::clone(&log_callback),
                            LogType::PushToRepo,
                            (e.code() == ErrorCode::Unmerged).to_string(),
                        );
                        return Err(e).map_err(|e| {
                            git2::Error::from_str(&format!("{} (at line {})", e.message(), line!()))
                        });
                    }
                }
            }

            _log(
                Arc::clone(&log_callback),
                LogType::PushToRepo,
                "Attempting rebase on REJECTED_NONFASTFORWARD3".to_string(),
            );

            if repo.state() != RepositoryState::Clean {
                if let Some(mut rebase) = repo.open_rebase(None).ok() {
                    swl!(rebase.abort())?;
                }
            }

            let remote_branch = swl!(repo.find_reference(&remote_branch_ref))?;
            let annotated_commit = swl!(repo.reference_to_annotated_commit(&remote_branch))?;
            let mut rebase =
                swl!(repo.rebase(None, Some(&annotated_commit), Some(&annotated_commit), None))?;

            while let Some(op) = rebase.next() {
                let commit_id = swl!(op)?.id();
                match rebase.commit(None, &swl!(repo.find_commit(commit_id))?.author(), None) {
                    Ok(_) => {}
                    Err(e) if e.code() == ErrorCode::Unmerged => {
                        _log(
                            Arc::clone(&log_callback),
                            LogType::PushToRepo,
                            "Unmerged changes found!".to_string(),
                        );
                        flutter_rust_bridge::spawn(async move {
                            merge_conflict_callback().await;
                        });
                        return Ok(Some(false));
                    }
                    Err(e) if e.code() == ErrorCode::Applied => {
                        _log(
                            Arc::clone(&log_callback),
                            LogType::PushToRepo,
                            "Skipping already applied patch".to_string(),
                        );
                        continue;
                    }
                    Err(e) => {
                        _log(
                            Arc::clone(&log_callback),
                            LogType::PushToRepo,
                            format!("Error: {}; code={}", e.message(), e.code() as i32),
                        );
                        return Err(e).map_err(|e| {
                            git2::Error::from_str(&format!("{} (at line {})", e.message(), line!()))
                        });
                    }
                }
            }

            swl!(rebase.finish(None))?;

            _log(
                Arc::clone(&log_callback),
                LogType::PushToRepo,
                "Push successful".to_string(),
            );
            _log(
                Arc::clone(&log_callback),
                LogType::PushToRepo,
                "Pushing changes".to_string(),
            );

            let mut callbacks2 = get_default_callbacks(Some(&provider), Some(&credentials));
            let push_error_clone2 = Arc::clone(&push_error);
            callbacks2.push_update_reference(move |refname, status| {
                if let Some(msg) = status {
                    *push_error_clone2.lock().unwrap() =
                        Some(format!("Remote rejected {}: {}", refname, msg));
                }
                Ok(())
            });
            let mut push_options2 = PushOptions::new();
            push_options2.remote_callbacks(callbacks2);

            swl!(remote.push(&[&refname], Some(&mut push_options2)))?;

            if let Some(err) = push_error.lock().unwrap().take() {
                _log(
                    Arc::clone(&log_callback),
                    LogType::PushToRepo,
                    format!("Push rejected by server after rebase: {}", err),
                );
                return Err(git2::Error::from_str(&err));
            }
        }
        Err(e) => {
            return Err(e).map_err(|e| {
                git2::Error::from_str(&format!("{} (at line {})", e.message(), line!()))
            })
        }
    }

    Ok(Some(true))
}

pub async fn stage_file_paths(
    path_string: &String,
    paths: Vec<String>,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::PushToRepo,
        "Getting local directory".to_string(),
    );
    let repo = swl!(Repository::open(&path_string))?;

    _log(
        Arc::clone(&log_callback),
        LogType::PushToRepo,
        "Retrieved Statuses".to_string(),
    );

    let mut index = swl!(repo.index())?;

    _log(
        Arc::clone(&log_callback),
        LogType::PushToRepo,
        "Adding Files to Stage".to_string(),
    );

    match index.add_all(paths.iter(), git2::IndexAddOption::DEFAULT, None) {
        Ok(_) => {}
        Err(_) => {
            swl!(index.update_all(paths.iter(), None))?;
        }
    }

    for path in &paths {
        let _ = index.conflict_remove(Path::new(path));
    }

    for path in &paths {
        if let Ok(mut sm) = repo.find_submodule(path) {
            if let Ok(sm_repo) = sm.open() {
                swl!(sm_repo.index()?.write())?;
                swl!(sm.add_to_index(false))?;
            }
        }
    }

    swl!(index.write())?;

    if !index.has_conflicts() {
        swl!(index.write_tree())?;
    }

    Ok(())
}

pub async fn unstage_file_paths(
    path_string: &String,
    paths: Vec<String>,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    if paths.is_empty() {
        return Ok(());
    }

    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::PushToRepo,
        "Getting local directory".to_string(),
    );
    let repo = swl!(Repository::open(&path_string))?;

    _log(
        Arc::clone(&log_callback),
        LogType::PushToRepo,
        "Retrieved Statuses".to_string(),
    );

    let mut index = swl!(repo.index())?;

    _log(
        Arc::clone(&log_callback),
        LogType::PushToRepo,
        "Removing Files from Stage".to_string(),
    );

    let head = swl!(repo.head())?;
    let commit = swl!(head.peel_to_commit())?;
    swl!(repo.reset_default(Some(commit.as_object()), paths.iter()))?;

    swl!(index.write())?;

    if !index.has_conflicts() {
        swl!(index.write_tree())?;
    }

    Ok(())
}

pub async fn get_recommended_action(
    path_string: &String,
    remote_name: &String,
    provider: &String,
    credentials: &(String, String),
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<Option<i32>, git2::Error> {
    let log_callback = Arc::new(log);
    let repo = swl!(git2::Repository::open(path_string))?;

    if repo.head().is_err() {
        _log(
            Arc::clone(&log_callback),
            LogType::RecommendedAction,
            "Unborn branch — no commits, no sync action applicable".to_string(),
        );
        return Ok(Some(-1));
    }

    let callbacks = get_default_callbacks(Some(&provider), Some(&credentials));
    let branch_name = get_branch_name_priv(&repo).unwrap_or_else(|| "master".to_string());

    if let Ok(mut remote) = repo.find_remote(remote_name) {
        swl!(remote.connect_auth(git2::Direction::Fetch, Some(callbacks), None))?;
        let remote_refs = swl!(remote.list())?;
        let tracking_ref_name = format!(
            "refs/remotes/{}/{}",
            remote.name().ok().flatten().unwrap_or(remote_name.as_str()),
            &branch_name
        );
        let mut found = false;

        if let Ok(tracking_ref) = repo.find_reference(&tracking_ref_name) {
            let target_ref_name = format!("refs/heads/{}", &branch_name);
            for r in remote_refs {
                if r.name() == target_ref_name.as_str() && tracking_ref.target() == Some(r.oid()) {
                    found = true;
                    break;
                }
            }
        } else {
            _log(
                Arc::clone(&log_callback),
                LogType::RecommendedAction,
                format!(
                    "Recommending action 0: No local tracking reference found. Expected ref: {}",
                    tracking_ref_name
                ),
            );
            return Ok(Some(0));
        }

        if !found {
            _log(
                Arc::clone(&log_callback),
                LogType::RecommendedAction,
                format!("Recommending action 0: Remote reference differs from local tracking reference. Ref: {}", tracking_ref_name)
            );
            return Ok(Some(0));
        }
        remote.disconnect().unwrap();
    }

    match has_local_changes_priv(&repo, &log_callback) {
        None => {
            _log(
                Arc::clone(&log_callback),
                LogType::RecommendedAction,
                "Recommending no action: local changes could not be determined".to_string(),
            );
            return Ok(None);
        }
        Some(true) => {
            _log(
                Arc::clone(&log_callback),
                LogType::RecommendedAction,
                "Recommending action 2: Staged or uncommitted files exist".to_string(),
            );
            return Ok(Some(2));
        }
        Some(false) => {}
    }

    if let Ok(head) = repo.head() {
        if let Ok(local_commit) = head.peel_to_commit() {
            if let Ok(remote_branch) = repo.find_branch(
                &format!("{}/{}", remote_name, head.shorthand().unwrap_or("")),
                git2::BranchType::Remote,
            ) {
                if let Ok(remote_commit) = remote_branch.get().peel_to_commit() {
                    if local_commit.id() != remote_commit.id() {
                        let (ahead, behind) =
                            swl!(repo.graph_ahead_behind(local_commit.id(), remote_commit.id()))?;
                        if ahead > 0 {
                            _log(
                                Arc::clone(&log_callback),
                                LogType::RecommendedAction,
                                format!("Recommending action 3: Local branch is ahead of remote by {} commits", ahead)
                            );
                            return Ok(Some(3));
                        } else if behind > 0 {
                            _log(
                                Arc::clone(&log_callback),
                                LogType::RecommendedAction,
                                format!("Recommending action 1: Local branch is behind remote by {} commits", behind)
                            );
                            return Ok(Some(1));
                        }
                        _log(
                            Arc::clone(&log_callback),
                            LogType::RecommendedAction,
                            "Recommending action 3: Unhandled commit difference".to_string(),
                        );
                        return Ok(Some(3));
                    }
                }
            }
        }
    }

    Ok(Some(-1))
}

pub async fn commit_changes(
    path_string: &String,
    commit_signing_credentials: Option<(String, String)>,
    author: &(String, String),
    sync_message: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::PushToRepo,
        "Getting local directory".to_string(),
    );
    let repo = swl!(Repository::open(&path_string))?;
    set_author(&repo, &author);

    if repo.state() == RepositoryState::Rebase || repo.state() == RepositoryState::RebaseMerge {
        _log(
            Arc::clone(&log_callback),
            LogType::PushToRepo,
            "Rebase in progress — committing via rebase".to_string(),
        );

        let mut rebase = swl!(repo.open_rebase(None))?;
        let sig = swl!(repo
            .signature()
            .or_else(|_| Signature::now(&author.0, &author.1)))?;

        swl!(rebase.commit(None, &sig, None))?;

        while let Some(op) = rebase.next() {
            let commit_id = swl!(op)?.id();
            let commit = swl!(repo.find_commit(commit_id))?;
            let author = commit.author().to_owned();
            match rebase.commit(None, &author, None) {
                Ok(_) => {}
                Err(e) if e.code() == ErrorCode::Applied => continue,
                Err(e) if e.code() == ErrorCode::Unmerged => {
                    _log(
                        Arc::clone(&log_callback),
                        LogType::PushToRepo,
                        "Subsequent rebase step has conflicts — leaving rebase in progress"
                            .to_string(),
                    );
                    return Ok(());
                }
                Err(e) => return Err(e),
            }
        }

        swl!(rebase.finish(None))?;

        _log(
            Arc::clone(&log_callback),
            LogType::PushToRepo,
            "Rebase finished successfully".to_string(),
        );

        return Ok(());
    }

    _log(
        Arc::clone(&log_callback),
        LogType::PushToRepo,
        "Retrieved Statuses".to_string(),
    );

    let mut index = swl!(repo.index())?;
    if index.has_conflicts() {
        let unmerged: Vec<String> = index
            .conflicts()
            .ok()
            .map(|iter| {
                iter.filter_map(|c| c.ok())
                    .filter_map(|c| {
                        c.our
                            .or(c.their)
                            .or(c.ancestor)
                            .map(|e| String::from_utf8_lossy(&e.path).into_owned())
                    })
                    .collect()
            })
            .unwrap_or_default();
        _log(
            Arc::clone(&log_callback),
            LogType::PushToRepo,
            format!(
                "Index has unresolved conflicts, cannot commit: {:?}",
                unmerged
            ),
        );
        let suffix = if unmerged.is_empty() {
            String::new()
        } else {
            format!(" Unmerged paths: {}", unmerged.join(", "))
        };
        return Err(git2::Error::from_str(&format!(
            "Cannot commit: unresolved merge conflicts exist. Please resolve conflicts first.{}",
            suffix
        )));
    }
    let updated_tree_oid = swl!(index.write_tree())?;

    _log(
        Arc::clone(&log_callback),
        LogType::PushToRepo,
        "Committing changes".to_string(),
    );

    let signature = swl!(repo
        .signature()
        .or_else(|_| Signature::now(&author.0, &author.1)))?;

    let parents = match repo
        .head()
        .ok()
        .and_then(|h| h.resolve().ok())
        .and_then(|h| h.peel_to_commit().ok())
    {
        Some(commit) => vec![commit],
        None => vec![],
    };

    let tree = swl!(repo.find_tree(updated_tree_oid))?;

    swl!(commit(
        &repo,
        Some("HEAD"),
        &signature,
        &sync_message,
        &tree,
        &parents.iter().collect::<Vec<_>>(),
        commit_signing_credentials,
        &log_callback,
    ))?;

    Ok(())
}

pub async fn upload_changes(
    path_string: &String,
    remote_name: &String,
    provider: &String,
    credentials: &(String, String),
    commit_signing_credentials: Option<(String, String)>,
    author: &(String, String),
    file_paths: Option<Vec<String>>,
    sync_message: &String,
    sync_callback: impl Fn() -> DartFnFuture<()> + Send + Sync + 'static,
    merge_conflict_callback: impl Fn() -> DartFnFuture<()> + Send + Sync + 'static,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<Option<bool>, git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::PushToRepo,
        "Getting local directory".to_string(),
    );
    let repo = swl!(Repository::open(&path_string))?;
    set_author(&repo, &author);

    _log(
        Arc::clone(&log_callback),
        LogType::PushToRepo,
        "Retrieved Statuses".to_string(),
    );

    let uncommitted_file_paths: Vec<(String, i32)> =
        get_staged_file_paths_priv(&repo, &log_callback)?
            .into_iter()
            .chain(get_uncommitted_file_paths_priv(&repo, true, &log_callback)?)
            .collect();

    let mut index = swl!(repo.index())?;

    let has_conflicts = index.has_conflicts();
    let initial_tree_oid = if !has_conflicts {
        match swl!(index.write_tree()) {
            Ok(oid) => Some(oid),
            Err(_) => None,
        }
    } else {
        None
    };

    if !uncommitted_file_paths.is_empty() {
        flutter_rust_bridge::spawn(async move {
            sync_callback().await;
        });
    }

    _log(
        Arc::clone(&log_callback),
        LogType::PushToRepo,
        "Adding Files to Stage".to_string(),
    );

    let paths: Vec<String> = if let Some(paths) = file_paths {
        paths
    } else {
        uncommitted_file_paths.into_iter().map(|(p, _)| p).collect()
    };

    match index.add_all(paths.iter(), git2::IndexAddOption::DEFAULT, None) {
        Ok(_) => {}
        Err(_) => {
            let non_submodule_paths: Vec<&String> = paths
                .iter()
                .filter(|path| repo.find_submodule(path).is_err())
                .collect();
            swl!(index.update_all(non_submodule_paths.iter(), None))?;
        }
    }

    for path in &paths {
        if let Ok(mut sm) = repo.find_submodule(path) {
            if let Ok(sm_repo) = sm.open() {
                swl!(sm_repo.index()?.write())?;
                swl!(sm.add_to_index(false))?;
            }
        }
    }

    swl!(index.write())?;

    if index.has_conflicts() {
        _log(
            Arc::clone(&log_callback),
            LogType::PushToRepo,
            "Index has unresolved conflicts, skipping commit".to_string(),
        );
        flutter_rust_bridge::spawn(async move {
            merge_conflict_callback().await;
        });
        return Ok(Some(false));
    }
    let updated_tree_oid = swl!(index.write_tree())?;

    let should_commit = match initial_tree_oid {
        Some(old) => old != updated_tree_oid,
        None => true,
    };

    // Only commit if the index has actually changed
    if should_commit {
        _log(
            Arc::clone(&log_callback),
            LogType::PushToRepo,
            "Index has changed, committing changes".to_string(),
        );

        let signature = swl!(repo
            .signature()
            .or_else(|_| Signature::now(&author.0, &author.1)))?;

        let parents = match repo
            .head()
            .ok()
            .and_then(|h| h.resolve().ok())
            .and_then(|h| h.peel_to_commit().ok())
        {
            Some(commit) => vec![commit],
            None => vec![],
        };

        let tree = swl!(repo.find_tree(updated_tree_oid))?;

        swl!(commit(
            &repo,
            Some("HEAD"),
            &signature,
            &sync_message,
            &tree,
            &parents.iter().collect::<Vec<_>>(),
            commit_signing_credentials,
            &log_callback,
        ))?;
    } else {
        _log(
            Arc::clone(&log_callback),
            LogType::PushToRepo,
            "No changes to index, skipping commit".to_string(),
        );
    }

    _log(
        Arc::clone(&log_callback),
        LogType::PushToRepo,
        "Added Files to Stage (optional)".to_string(),
    );

    push_changes_priv(
        &repo,
        &remote_name,
        &provider,
        &credentials,
        merge_conflict_callback,
        &log_callback,
    )
}

pub async fn force_pull(
    path_string: String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::ForcePull,
        "Getting local directory".to_string(),
    );
    let repo = swl!(Repository::open(&path_string))?;
    swl!(repo.cleanup_state())?;

    let fetch_commit = match repo.find_reference("FETCH_HEAD") {
        Ok(r) => swl!(repo.reference_to_annotated_commit(&r))?,
        Err(_) => {
            return Err(git2::Error::from_str(
                "No fetch data found. Please fetch or sync before force pulling.",
            ));
        }
    };

    let git_dir = repo.path();
    let rebase_head_path = git_dir.join("rebase-merge").join("head-name");
    let refname = if rebase_head_path.exists() {
        let content =
            swl!(
                fs::read_to_string(&rebase_head_path).map_err(|err| git2::Error::from_str(
                    &format!("Failed to read rebase head-name file: {}", err)
                ))
            )?;

        content.trim().to_string()
    } else {
        let head = swl!(repo.head())?;
        let resolved_head = swl!(head.resolve())?;
        let mut branch_name = swl!(resolved_head
            .shorthand()
            .map_err(|_| git2::Error::from_str("Could not determine branch name")))?
        .to_string();

        let orig_head_path = git_dir.join("ORIG_HEAD");
        if branch_name == "HEAD" && orig_head_path.exists() {
            let content =
                swl!(
                    fs::read_to_string(&orig_head_path).map_err(|err| git2::Error::from_str(
                        &format!("Failed to read orig_head file: {}", err)
                    ))
                )?;
            let orig_commit_id = content.trim();
            let orig_commit = swl!(repo.find_commit(parse_oid(&repo, orig_commit_id)?))?;
            let branches = swl!(repo.branches(None))?;

            for branch in branches {
                let (branch_ref, _) = swl!(branch)?;
                let branch_commit = swl!(repo.reference_to_annotated_commit(&branch_ref.get()))?;

                if orig_commit.id() == branch_commit.id() {
                    branch_name = match branch_ref.name() {
                        Ok(Some(name)) => name.to_string(),
                        Ok(None) | Err(_) => {
                            return Err(git2::Error::from_str("Unable to determine branch name"))
                                .map_err(|e| {
                                    git2::Error::from_str(&format!(
                                        "{} (at line {})",
                                        e.message(),
                                        line!()
                                    ))
                                })
                        }
                    };
                    break;
                }
            }
        }

        format!("refs/heads/{}", branch_name)
    };

    let mut reference = swl!(repo.find_reference(&refname))?;
    swl!(reference.set_target(fetch_commit.id(), "force pull"))?;
    swl!(repo.set_head(&refname))?;
    tokio::task::block_in_place(|| {
        swl!(repo.checkout_head(Some(
            git2::build::CheckoutBuilder::new()
                .force()
                .allow_conflicts(true)
                .conflict_style_merge(true),
        )))
    })?;

    _log(
        Arc::clone(&log_callback),
        LogType::ForcePull,
        "Force pull successful".to_string(),
    );

    Ok(())
}

pub async fn force_push(
    path_string: String,
    remote_name: String,
    provider: String,
    credentials: (String, String),
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::ForcePush,
        "Getting local directory".to_string(),
    );
    let repo = swl!(Repository::open(&path_string))?;
    configure_network_timeouts(&repo);

    let mut remote = swl!(repo.find_remote(&remote_name))?;
    let push_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

    let mut callbacks = get_default_callbacks(Some(&provider), Some(&credentials));
    let push_error_clone = Arc::clone(&push_error);
    callbacks.push_update_reference(move |refname, status| {
        if let Some(msg) = status {
            *push_error_clone.lock().unwrap() =
                Some(format!("Remote rejected {}: {}", refname, msg));
        }
        Ok(())
    });

    let mut push_options = PushOptions::new();
    push_options.remote_callbacks(callbacks);

    let git_dir = repo.path();
    let rebase_head_path = git_dir.join("rebase-merge").join("head-name");
    let refname = if rebase_head_path.exists() {
        let content =
            swl!(
                fs::read_to_string(&rebase_head_path).map_err(|err| git2::Error::from_str(
                    &format!("Failed to read rebase head-name file: {}", err)
                ))
            )?;

        let rebase_merge = git_dir.join("rebase-merge");
        let rebase_apply = git_dir.join("rebase-apply");

        if rebase_merge.exists() {
            fs::remove_dir_all(rebase_merge).unwrap();
        }

        if rebase_apply.exists() {
            fs::remove_dir_all(rebase_apply).unwrap();
        }

        format!("+{}", content.trim().to_string())
    } else {
        let head = swl!(repo.head())?;
        let resolved_head = swl!(head.resolve())?;
        let mut branch_name = swl!(resolved_head
            .shorthand()
            .map_err(|_| git2::Error::from_str("Could not determine branch name")))?
        .to_string();

        let orig_head_path = git_dir.join("ORIG_HEAD");
        if branch_name == "HEAD" && orig_head_path.exists() {
            let content =
                swl!(
                    fs::read_to_string(&orig_head_path).map_err(|err| git2::Error::from_str(
                        &format!("Failed to read orig_head file: {}", err)
                    ))
                )?;
            let orig_commit_id = content.trim();
            let orig_commit = swl!(repo.find_commit(parse_oid(&repo, orig_commit_id)?))?;
            let branches = swl!(repo.branches(None))?;

            for branch in branches {
                let (branch_ref, _) = swl!(branch)?;
                let branch_commit = swl!(repo.reference_to_annotated_commit(&branch_ref.get()))?;

                if orig_commit.id() == branch_commit.id() {
                    branch_name = match branch_ref.name() {
                        Ok(Some(name)) => name.to_string(),
                        Ok(None) | Err(_) => {
                            return Err(git2::Error::from_str("Unable to determine branch name"))
                                .map_err(|e| {
                                    git2::Error::from_str(&format!(
                                        "{} (at line {})",
                                        e.message(),
                                        line!()
                                    ))
                                })
                        }
                    };
                    break;
                }
            }
        }

        format!("+refs/heads/{}", branch_name)
    };

    _log(
        Arc::clone(&log_callback),
        LogType::ForcePush,
        "Force pushing changes".to_string(),
    );

    remote.push(&[&refname], Some(&mut push_options))?;

    if let Some(err) = push_error.lock().unwrap().take() {
        _log(
            Arc::clone(&log_callback),
            LogType::ForcePush,
            format!("Force push rejected by server: {}", err),
        );
        return Err(git2::Error::from_str(&err));
    }

    _log(
        Arc::clone(&log_callback),
        LogType::ForcePush,
        "Force push successful".to_string(),
    );

    Ok(())
}

pub async fn upload_and_overwrite(
    path_string: String,
    remote_name: String,
    provider: String,
    credentials: (String, String),
    commit_signing_credentials: Option<(String, String)>,
    author: (String, String),
    sync_message: String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::ForcePush,
        "Getting local directory".to_string(),
    );
    let repo = swl!(Repository::open(&path_string))?;
    configure_network_timeouts(&repo);
    set_author(&repo, &author);

    if repo.state() == RepositoryState::Merge
        || repo.state() == RepositoryState::Rebase
        || repo.state() == RepositoryState::RebaseMerge
    {
        let mut rebase = swl!(repo.open_rebase(None))?;
        swl!(rebase.abort())?;
    }

    if !get_staged_file_paths_priv(&repo, &log_callback)?.is_empty()
        || !get_uncommitted_file_paths_priv(&repo, true, &log_callback)?.is_empty()
    {
        let mut index = swl!(repo.index())?;

        _log(
            Arc::clone(&log_callback),
            LogType::ForcePush,
            "Adding Files to Stage".to_string(),
        );

        swl!(index.add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None))?;
        swl!(index.write())?;

        let signature = swl!(repo
            .signature()
            .or_else(|_| Signature::now(&author.0, &author.1)))?;

        let parent_commit = swl!(repo.head()?.resolve()?.peel_to_commit())?;
        let tree_oid = swl!(index.write_tree())?;
        let tree = swl!(repo.find_tree(tree_oid))?;

        _log(
            Arc::clone(&log_callback),
            LogType::ForcePush,
            "Committing changes".to_string(),
        );
        swl!(commit(
            &repo,
            Some("HEAD"),
            &signature,
            &sync_message,
            &tree,
            &[&parent_commit],
            commit_signing_credentials,
            &log_callback,
        ))?;
    }

    let mut remote = swl!(repo.find_remote(&remote_name))?;
    let push_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

    let mut callbacks = get_default_callbacks(Some(&provider), Some(&credentials));
    let push_error_clone = Arc::clone(&push_error);
    callbacks.push_update_reference(move |refname, status| {
        if let Some(msg) = status {
            *push_error_clone.lock().unwrap() =
                Some(format!("Remote rejected {}: {}", refname, msg));
        }
        Ok(())
    });

    let mut push_options = PushOptions::new();
    push_options.remote_callbacks(callbacks);

    let git_dir = repo.path();
    let rebase_head_path = git_dir.join("rebase-merge").join("head-name");
    let refname = if rebase_head_path.exists() {
        let content =
            swl!(
                fs::read_to_string(&rebase_head_path).map_err(|err| git2::Error::from_str(
                    &format!("Failed to read rebase head-name file: {}", err)
                ))
            )?;

        let rebase_merge = git_dir.join("rebase-merge");
        let rebase_apply = git_dir.join("rebase-apply");

        if rebase_merge.exists() {
            fs::remove_dir_all(rebase_merge).unwrap();
        }

        if rebase_apply.exists() {
            fs::remove_dir_all(rebase_apply).unwrap();
        }

        format!("+{}", content.trim().to_string())
    } else {
        let head = swl!(repo.head())?;
        let resolved_head = swl!(head.resolve())?;
        let mut branch_name = swl!(resolved_head
            .shorthand()
            .map_err(|_| git2::Error::from_str("Could not determine branch name")))?
        .to_string();

        let orig_head_path = git_dir.join("ORIG_HEAD");
        if branch_name == "HEAD" && orig_head_path.exists() {
            let content =
                swl!(
                    fs::read_to_string(&orig_head_path).map_err(|err| git2::Error::from_str(
                        &format!("Failed to read orig_head file: {}", err)
                    ))
                )?;
            let orig_commit_id = content.trim();
            let orig_commit = swl!(repo.find_commit(parse_oid(&repo, orig_commit_id)?))?;
            let branches = swl!(repo.branches(None))?;

            for branch in branches {
                let (branch_ref, _) = swl!(branch)?;
                let branch_commit = swl!(repo.reference_to_annotated_commit(&branch_ref.get()))?;

                if orig_commit.id() == branch_commit.id() {
                    branch_name = match branch_ref.name() {
                        Ok(Some(name)) => name.to_string(),
                        Ok(None) | Err(_) => {
                            return Err(git2::Error::from_str("Unable to determine branch name"))
                                .map_err(|e| {
                                    git2::Error::from_str(&format!(
                                        "{} (at line {})",
                                        e.message(),
                                        line!()
                                    ))
                                })
                        }
                    };
                    break;
                }
            }
        }

        format!("+refs/heads/{}", branch_name)
    };

    _log(
        Arc::clone(&log_callback),
        LogType::ForcePush,
        "Force pushing changes".to_string(),
    );

    remote.push(&[&refname], Some(&mut push_options))?;

    if let Some(err) = push_error.lock().unwrap().take() {
        _log(
            Arc::clone(&log_callback),
            LogType::ForcePush,
            format!("Force push rejected by server: {}", err),
        );
        return Err(git2::Error::from_str(&err));
    }

    _log(
        Arc::clone(&log_callback),
        LogType::ForcePush,
        "Force push successful".to_string(),
    );

    Ok(())
}

pub async fn download_and_overwrite(
    path_string: String,
    remote_name: String,
    provider: String,
    credentials: (String, String),
    author: (String, String),
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::ForcePull,
        "Getting local directory".to_string(),
    );
    let repo = swl!(Repository::open(&path_string))?;
    set_author(&repo, &author);
    swl!(repo.cleanup_state())?;

    let mut remote = swl!(repo.find_remote(&remote_name))?;
    configure_network_timeouts(&repo);

    let callbacks = get_default_callbacks(Some(&provider), Some(&credentials));
    let mut fetch_options = FetchOptions::new();
    fetch_options.prune(git2::FetchPrune::On);
    fetch_options.update_fetchhead(true);
    fetch_options.remote_callbacks(callbacks);
    fetch_options.download_tags(git2::AutotagOption::All);

    _log(
        Arc::clone(&log_callback),
        LogType::ForcePull,
        "Force fetching changes".to_string(),
    );

    let git_dir = repo.path();
    let rebase_head_path = git_dir.join("rebase-merge").join("head-name");
    let refname = if rebase_head_path.exists() {
        let content =
            swl!(
                fs::read_to_string(&rebase_head_path).map_err(|err| git2::Error::from_str(
                    &format!("Failed to read rebase head-name file: {}", err)
                ))
            )?;

        content.trim().to_string()
    } else {
        let head = swl!(repo.head())?;
        let resolved_head = swl!(head.resolve())?;
        let mut branch_name = swl!(resolved_head
            .shorthand()
            .map_err(|_| git2::Error::from_str("Could not determine branch name")))?
        .to_string();

        let orig_head_path = git_dir.join("ORIG_HEAD");
        if branch_name == "HEAD" && orig_head_path.exists() {
            let content =
                swl!(
                    fs::read_to_string(&orig_head_path).map_err(|err| git2::Error::from_str(
                        &format!("Failed to read orig_head file: {}", err)
                    ))
                )?;
            let orig_commit_id = content.trim();
            let orig_commit = swl!(repo.find_commit(parse_oid(&repo, orig_commit_id)?))?;
            let branches = swl!(repo.branches(None))?;

            for branch in branches {
                let (branch_ref, _) = swl!(branch)?;
                let branch_commit = swl!(repo.reference_to_annotated_commit(&branch_ref.get()))?;

                if orig_commit.id() == branch_commit.id() {
                    branch_name = match branch_ref.name() {
                        Ok(Some(name)) => name.to_string(),
                        Ok(None) | Err(_) => {
                            return Err(git2::Error::from_str("Unable to determine branch name"))
                                .map_err(|e| {
                                    git2::Error::from_str(&format!(
                                        "{} (at line {})",
                                        e.message(),
                                        line!()
                                    ))
                                })
                        }
                    };
                    break;
                }
            }
        }

        format!("refs/heads/{}", branch_name)
    };

    swl!(remote.fetch::<&str>(&[], Some(&mut fetch_options), None))?;

    let branch = refname.strip_prefix("refs/heads/").unwrap_or("master");
    let tracking_ref_name = format!("refs/remotes/{}/{}", remote_name, branch);
    let fetch_commit = swl!(repo
        .find_reference(&tracking_ref_name)
        .and_then(|r| repo.reference_to_annotated_commit(&r)))?;

    let mut reference = swl!(repo.find_reference(&refname))?;
    swl!(reference.set_target(fetch_commit.id(), "force pull"))?;
    swl!(repo.set_head(&refname))?;
    tokio::task::block_in_place(|| {
        swl!(repo.checkout_head(Some(
            git2::build::CheckoutBuilder::new()
                .force()
                .allow_conflicts(true)
                .conflict_style_merge(true),
        )))
    })?;

    _log(
        Arc::clone(&log_callback),
        LogType::ForcePull,
        "Force pull successful".to_string(),
    );

    Ok(())
}

pub async fn discard_changes(
    path_string: &String,
    file_paths: Vec<String>,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::DiscardChanges,
        "Getting local directory".to_string(),
    );
    let repo = swl!(Repository::open(path_string))?;
    let mut index = swl!(repo.index())?;

    for file_path in &file_paths {
        let is_tracked = index.get_path(Path::new(file_path), 0).is_some();

        if is_tracked {
            let mut checkout = git2::build::CheckoutBuilder::new();
            checkout.force();
            checkout.path(file_path);

            tokio::task::block_in_place(|| {
                swl!(repo.checkout_index(Some(&mut index), Some(&mut checkout)))
            })?;
        } else {
            let full_path = Path::new(path_string).join(file_path);

            if full_path.exists() {
                swl!(std::fs::remove_file(&full_path)
                    .map_err(|e| git2::Error::from_str(&format!("Failed to remove file: {}", e))))?;
            }
        }
    }

    Ok(())
}

pub async fn get_conflicting(
    path_string: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<Vec<(String, ConflictType)>, git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::ConflictingFiles,
        "Getting local directory".to_string(),
    );
    let repo = swl!(Repository::open(path_string))?;

    let index = swl!(repo.index())?;
    let mut conflicts = Vec::new();

    swl!(index.conflicts())?.for_each(|conflict| {
        if let Ok(conflict) = conflict {
            if let Some(ours) = conflict.our {
                conflicts.push((
                    String::from_utf8_lossy(&ours.path).to_string(),
                    ConflictType::Text,
                ));
            }
            if let Some(theirs) = conflict.their {
                conflicts.push((
                    String::from_utf8_lossy(&theirs.path).to_string(),
                    ConflictType::Text,
                ));
            }
        }
    });

    Ok(conflicts)
}

pub async fn get_staged_file_paths(
    path_string: &str,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<Vec<(String, i32)>, git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::StagedFiles,
        "Getting local directory".to_string(),
    );
    let repo = swl!(Repository::open(path_string))?;

    get_staged_file_paths_priv(&repo, &log_callback)
}

fn get_staged_file_paths_priv(
    repo: &Repository,
    log_callback: &Arc<impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static>,
) -> Result<Vec<(String, i32)>, git2::Error> {
    _log(
        Arc::clone(&log_callback),
        LogType::StagedFiles,
        "Getting staged files".to_string(),
    );

    let mut opts = StatusOptions::new();
    opts.include_untracked(false);
    opts.include_ignored(false);
    opts.update_index(true);
    opts.show(git2::StatusShow::Index);
    let statuses = swl!(repo.statuses(Some(&mut opts)))?;

    let mut file_paths = Vec::new();

    for entry in statuses.iter() {
        let path = entry.path().unwrap_or_default();
        let status = entry.status();

        if path.ends_with('/') && repo.find_submodule(&path[..path.len() - 1]).is_ok() {
            continue;
        }

        if let Ok(mut submodule) = repo.find_submodule(path) {
            submodule.reload(true).ok();
            let head_oid = submodule.head_id();
            let index_oid = submodule.index_id();

            if head_oid != index_oid {
                file_paths.push((path.to_string(), 1));
            }
            continue;
        }

        match status {
            Status::INDEX_MODIFIED => {
                file_paths.push((path.to_string(), 1));
            }
            Status::INDEX_DELETED => {
                file_paths.push((path.to_string(), 2));
            }
            Status::INDEX_NEW => {
                file_paths.push((path.to_string(), 3));
            }
            _ => {}
        }
    }

    Ok(file_paths)
}

pub async fn get_uncommitted_file_paths(
    path_string: &str,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<Vec<(String, i32)>, git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::UncommittedFiles,
        "Getting local directory".to_string(),
    );
    let repo = swl!(Repository::open(path_string))?;

    _log(
        Arc::clone(&log_callback),
        LogType::UncommittedFiles,
        "Getting local directory".to_string(),
    );

    get_uncommitted_file_paths_priv(&repo, true, &log_callback)
}

fn get_uncommitted_file_paths_priv(
    repo: &Repository,
    include_untracked: bool,
    log_callback: &Arc<impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static>,
) -> Result<Vec<(String, i32)>, git2::Error> {
    let mut opts = StatusOptions::new();
    opts.include_untracked(include_untracked);
    opts.recurse_untracked_dirs(include_untracked);
    opts.include_ignored(false);
    opts.update_index(true);
    opts.show(git2::StatusShow::Workdir);
    let statuses = swl!(repo.statuses(Some(&mut opts)))?;

    let mut file_paths = Vec::new();

    _log(
        Arc::clone(&log_callback),
        LogType::UncommittedFiles,
        "Getting uncommitted file paths".to_string(),
    );

    for entry in statuses.iter() {
        let path = entry.path().unwrap_or_default();
        let status = entry.status();

        if path.ends_with('/') && repo.find_submodule(&path[..path.len() - 1]).is_ok() {
            continue;
        }

        if let Ok(mut submodule) = repo.find_submodule(path) {
            submodule.reload(true).ok();
            let head_oid = submodule.head_id();
            let index_oid = submodule.index_id();
            let workdir_oid = submodule.workdir_id();

            if head_oid != index_oid || head_oid != workdir_oid {
                file_paths.push((path.to_string(), 1)); // Submodule ref changed
            }
            continue;
        }

        match status {
            Status::WT_MODIFIED => {
                file_paths.push((path.to_string(), 1)); // Change
            }
            Status::WT_DELETED => {
                file_paths.push((path.to_string(), 2)); // Deletion
            }
            Status::WT_NEW => {
                file_paths.push((path.to_string(), 3)); // Addition
            }
            _ => {}
        }
    }

    Ok(file_paths)
}

fn has_local_changes_priv(
    repo: &Repository,
    log_callback: &Arc<impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static>,
) -> Option<bool> {
    _log(
        Arc::clone(&log_callback),
        LogType::RecommendedAction,
        "Checking for local changes".to_string(),
    );

    let mut opts = StatusOptions::new();
    opts.include_untracked(true);
    opts.include_ignored(false);
    opts.update_index(true);
    let statuses = match repo.statuses(Some(&mut opts)) {
        Ok(s) => s,
        Err(e) => {
            _log(
                Arc::clone(&log_callback),
                LogType::RecommendedAction,
                format!("Could not read status: {}", e.message()),
            );
            return None;
        }
    };

    let index_flags = Status::INDEX_NEW | Status::INDEX_MODIFIED | Status::INDEX_DELETED;
    let wt_flags = Status::WT_NEW | Status::WT_MODIFIED | Status::WT_DELETED;
    let relevant_flags = index_flags | wt_flags;

    for entry in statuses.iter() {
        let path = entry.path().unwrap_or_default();

        if path.ends_with('/') && repo.find_submodule(&path[..path.len() - 1]).is_ok() {
            continue;
        }

        if let Ok(mut submodule) = repo.find_submodule(path) {
            submodule.reload(true).ok();
            let head_oid = submodule.head_id();
            let index_oid = submodule.index_id();
            let workdir_oid = submodule.workdir_id();

            if head_oid != index_oid || head_oid != workdir_oid {
                return Some(true);
            }
            continue;
        }

        if entry.status().intersects(relevant_flags) {
            return Some(true);
        }
    }

    Some(false)
}

pub async fn abort_merge(
    path_string: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    let repo = Repository::open(path_string)?;
    let merge_head_path = repo.path().join("MERGE_HEAD");
    let revert_head_path = repo.path().join("REVERT_HEAD");
    let cherry_pick_head_path = repo.path().join("CHERRY_PICK_HEAD");

    _log(
        Arc::clone(&log_callback),
        LogType::Global,
        format!("path: {}", merge_head_path.to_string_lossy()),
    );

    if Path::new(&merge_head_path).exists()
        || Path::new(&revert_head_path).exists()
        || Path::new(&cherry_pick_head_path).exists()
    {
        _log(
            Arc::clone(&log_callback),
            LogType::Global,
            "merge head exists".to_string(),
        );
        let head = swl!(swl!(repo.head())?.peel_to_commit())?;
        swl!(repo.reset(head.as_object(), ResetType::Hard, None))?;
        swl!(repo.cleanup_state())?;
    }

    if repo.state() == RepositoryState::Merge
        || repo.state() == RepositoryState::Rebase
        || repo.state() == RepositoryState::RebaseMerge
    {
        _log(
            Arc::clone(&log_callback),
            LogType::Global,
            "rebase exists".to_string(),
        );

        let rebase_merge_path = repo.path().join("rebase-merge/msgnum");
        if rebase_merge_path.exists() && fs::metadata(&rebase_merge_path).unwrap().len() == 0 {
            fs::remove_file(&rebase_merge_path).unwrap();
        }

        let mut rebase = swl!(repo.open_rebase(None))?;
        swl!(rebase.abort())?;
    }

    Ok(())
}

pub async fn generate_ssh_key(
    _format: &str,
    passphrase: &str,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> (String, String) {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::Global,
        "Generating Keys".to_string(),
    );

    let key_pair = KeyPair::generate(KeyType::ED25519, 256).unwrap();

    let private_key = key_pair
        .serialize_openssh(
            if passphrase.is_empty() {
                None
            } else {
                Some(passphrase)
            },
            osshkeys::cipher::Cipher::Null,
        )
        .unwrap();

    let public_key = key_pair.serialize_publickey().unwrap();

    (private_key, public_key)
}

pub async fn get_branch_name(
    path_string: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<Option<String>, git2::Error> {
    let log_callback = Arc::new(log);

    let repo = swl!(Repository::open(path_string))?;
    let branch_name = get_branch_name_priv(&repo);

    if branch_name == None {
        _log(
            Arc::clone(&log_callback),
            LogType::Global,
            "Failed to get HEAD".to_string(),
        );
    }

    Ok(branch_name)
}

fn get_branch_name_priv(repo: &Repository) -> Option<String> {
    let head = match repo.head() {
        Ok(h) => h,
        Err(_) => {
            return None;
        }
    };

    if head.is_branch() {
        return Some(head.shorthand().unwrap().to_string());
    } else if let Ok(name) = head.name() {
        if name.starts_with("refs/remotes/") {
            return Some(name.trim_start_matches("refs/remotes/").to_string());
        }
    }

    None
}

pub async fn get_branch_names(
    path_string: &String,
    remote: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<Vec<String>, git2::Error> {
    let log_callback = Arc::new(log);
    _log(
        Arc::clone(&log_callback),
        LogType::BranchNames,
        "Getting local directory".to_string(),
    );
    let repo = swl!(Repository::open(path_string))?;

    let mut local_set = std::collections::HashSet::new();
    let mut remote_set = std::collections::HashSet::new();

    let local_branches = swl!(repo.branches(Some(BranchType::Local)))?;
    for branch_result in local_branches {
        if let Ok((branch, _)) = branch_result {
            if let Some(name) = branch.name().ok().flatten() {
                local_set.insert(name.to_string());
            }
        }
    }

    let remote_branches = swl!(repo.branches(Some(BranchType::Remote)))?;
    for branch_result in remote_branches {
        if let Ok((branch, _)) = branch_result {
            if let Some(name) = branch.name().ok().flatten() {
                if name.contains("HEAD") {
                    continue;
                }

                if let Some(stripped_name) = name.strip_prefix(&format!("{}/", remote.to_string()))
                {
                    remote_set.insert(stripped_name.to_string());
                } else {
                    remote_set.insert(name.to_string());
                }
            }
        }
    }

    let mut all_names: std::collections::HashSet<String> = std::collections::HashSet::new();
    for name in &local_set {
        all_names.insert(name.clone());
    }
    for name in &remote_set {
        all_names.insert(name.clone());
    }

    Ok(all_names
        .into_iter()
        .map(|name| {
            let is_local = local_set.contains(&name);
            let is_remote = remote_set.contains(&name);
            let location = if is_local && is_remote {
                "both"
            } else if is_local {
                "local"
            } else {
                "remote"
            };
            format!("{}======={}", name, location)
        })
        .collect())
}

pub async fn set_remote_url(
    path_string: &String,
    remote_name: &String,
    new_remote_url: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::SetRemoteUrl,
        "Getting local directory".to_string(),
    );
    let repo = swl!(Repository::open(path_string))?;
    repo.remote_set_url(&remote_name, &new_remote_url)?;

    Ok(())
}

pub async fn list_remotes(
    path_string: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<Vec<String>, git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::ListRemotes,
        "Listing remotes".to_string(),
    );
    let repo = swl!(Repository::open(path_string))?;
    let remotes = swl!(repo.remotes())?;
    Ok(remotes
        .iter()
        .filter_map(|r| r.ok().flatten().map(|s| s.to_string()))
        .collect())
}

pub async fn init_repository(
    path_string: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::InitRepo,
        "Initialising repository".to_string(),
    );
    let mut opts = git2::RepositoryInitOptions::new();
    opts.initial_head("main");
    Repository::init_opts(Path::new(path_string), &opts)?;
    Ok(())
}

pub async fn set_head_to_branch(
    path_string: &String,
    branch_name: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);
    let repo = swl!(Repository::open(path_string))?;

    _log(
        Arc::clone(&log_callback),
        LogType::CreateBranch,
        format!("Setting HEAD to refs/heads/{}", branch_name),
    );

    repo.set_head(&format!("refs/heads/{}", branch_name))?;
    Ok(())
}

pub async fn add_remote(
    path_string: &String,
    remote_name: &String,
    remote_url: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::AddRemote,
        "Adding remote".to_string(),
    );
    let repo = swl!(Repository::open(path_string))?;
    repo.remote(&remote_name, &remote_url)?;

    Ok(())
}

pub async fn delete_remote(
    path_string: &String,
    remote_name: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::DeleteRemote,
        "Deleting remote".to_string(),
    );
    let repo = swl!(Repository::open(path_string))?;
    repo.remote_delete(&remote_name)?;

    Ok(())
}

pub async fn rename_remote(
    path_string: &String,
    old_name: &String,
    new_name: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::RenameRemote,
        "Renaming remote".to_string(),
    );
    let repo = swl!(Repository::open(path_string))?;
    let _problematic_refspecs = repo.remote_rename(&old_name, &new_name)?;

    Ok(())
}

pub async fn checkout_branch(
    path_string: &String,
    remote: &String,
    branch_name: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::CheckoutBranch,
        "Getting local directory".to_string(),
    );
    let repo = swl!(Repository::open(path_string))?;
    let branch = match repo.find_branch(&branch_name, git2::BranchType::Local) {
        Ok(branch) => branch,
        Err(e) => {
            if e.code() == ErrorCode::NotFound {
                let remote_branch_name = format!("{}/{}", remote, branch_name);
                let remote_branch =
                    swl!(repo.find_branch(&remote_branch_name, git2::BranchType::Remote))?;
                let target = swl!(remote_branch
                    .get()
                    .target()
                    .ok_or_else(|| git2::Error::from_str("Invalid remote branch")))?;
                swl!(repo.branch(branch_name, &repo.find_commit(target)?, false))?
            } else {
                return Err(e).map_err(|e| {
                    git2::Error::from_str(&format!("{} (at line {})", e.message(), line!()))
                });
            }
        }
    };

    let object = swl!(branch.get().peel(git2::ObjectType::Commit))?;

    let mut checkout_builder = git2::build::CheckoutBuilder::new();
    checkout_builder.force();

    tokio::task::block_in_place(|| swl!(repo.checkout_tree(&object, Some(&mut checkout_builder))))?;

    let refname = format!("refs/heads/{}", branch_name);
    swl!(repo.set_head(&refname))?;

    Ok(())
}

pub async fn get_disable_ssl(git_dir: &str) -> bool {
    if let Ok(repo) = Repository::open(git_dir) {
        if let Ok(config) = repo.config() {
            if let Ok(value) = config.get_string("http.sslVerify") {
                return value.eq_ignore_ascii_case("false");
            }
        }
    }
    false
}

pub async fn set_disable_ssl(git_dir: &str, disable: bool) {
    if let Ok(repo) = Repository::open(git_dir) {
        if let Ok(mut config) = repo.config() {
            let value = if disable { "false" } else { "true" };
            let _ = config.set_str("http.sslVerify", value);
        }
    }
}

pub async fn create_branch(
    path_string: &String,
    new_branch_name: &String,
    remote_name: &String,
    source_branch_name: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::Global,
        format!(
            "Creating new branch '{}' from '{}'",
            new_branch_name, source_branch_name
        ),
    );

    let repo = swl!(Repository::open(Path::new(path_string)))?;

    let current_branch = get_branch_name_priv(&repo);

    // If we're not on the source branch, check it out first
    if current_branch.as_deref() != Some(source_branch_name) {
        swl!(
            checkout_branch(
                path_string,
                &remote_name,
                source_branch_name,
                |_level: LogType, _msg: String| Box::pin(async {})
            )
            .await
        )?;
    }

    // Get the commit that the source branch points to
    let source_branch = swl!(repo.find_branch(source_branch_name, BranchType::Local))?;
    let source_commit = swl!(source_branch.get().peel_to_commit())?;

    // Create the new branch pointing to the same commit
    let new_branch = swl!(repo.branch(new_branch_name, &source_commit, false))?;

    _log(
        Arc::clone(&log_callback),
        LogType::Global,
        format!("New branch '{}' created", new_branch_name),
    );

    // Check out the new branch
    let object = swl!(new_branch.get().peel(git2::ObjectType::Commit))?;

    let mut checkout_builder = git2::build::CheckoutBuilder::new();
    checkout_builder.safe();

    tokio::task::block_in_place(|| swl!(repo.checkout_tree(&object, Some(&mut checkout_builder))))?;

    let refname = format!("refs/heads/{}", new_branch_name);
    swl!(repo.set_head(&refname))?;

    _log(
        Arc::clone(&log_callback),
        LogType::Global,
        format!("Switched to new branch '{}'", new_branch_name),
    );

    Ok(())
}

pub async fn rename_branch(
    path_string: &String,
    old_name: &String,
    new_name: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::RenameBranch,
        format!("Renaming branch '{}' to '{}'", old_name, new_name),
    );

    let repo = swl!(Repository::open(Path::new(path_string)))?;
    let mut branch = swl!(repo.find_branch(old_name, BranchType::Local))?;
    swl!(branch.rename(new_name, false))?;

    _log(
        Arc::clone(&log_callback),
        LogType::RenameBranch,
        format!("Branch renamed from '{}' to '{}'", old_name, new_name),
    );

    Ok(())
}

pub async fn delete_branch(
    path_string: &String,
    branch_name: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::DeleteBranch,
        format!("Deleting branch '{}'", branch_name),
    );

    let repo = swl!(Repository::open(Path::new(path_string)))?;
    let mut branch = swl!(repo.find_branch(branch_name, BranchType::Local))?;
    swl!(branch.delete())?;

    _log(
        Arc::clone(&log_callback),
        LogType::DeleteBranch,
        format!("Branch '{}' deleted", branch_name),
    );

    Ok(())
}

pub async fn recreate_deleted_index(path_string: String) -> Result<(), git2::Error> {
    let repo = swl!(Repository::open(&path_string))?;
    let head = match repo.head() {
        Ok(h) => h,
        Err(_) => return Ok(()), // Empty repo, no HEAD to reset to
    };
    let commit = swl!(head.peel_to_commit())?;
    swl!(repo.reset(commit.as_object(), ResetType::Mixed, None))?;
    Ok(())
}

pub async fn prune_corrupted_loose_objects(path_string: String) -> Result<(), git2::Error> {
    let repo = swl!(Repository::open(&path_string))?;
    let odb = swl!(repo.odb())?;
    let loose_name_len = oid_hex_len(&repo) - 2;
    let objects_dir = Path::new(&path_string).join(".git").join("objects");
    let mut pruned = 0u32;

    if !objects_dir.is_dir() {
        return Ok(());
    }

    let entries = match fs::read_dir(&objects_dir) {
        Ok(e) => e,
        Err(_) => return Ok(()),
    };

    for dir_entry in entries.flatten() {
        let dir_name = dir_entry.file_name();
        let dir_name_str = match dir_name.to_str() {
            Some(s) => s,
            None => continue,
        };

        // Only look at 2-char hex prefix directories
        if dir_name_str.len() != 2 || !dir_name_str.chars().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }

        let sub_entries = match fs::read_dir(dir_entry.path()) {
            Ok(e) => e,
            Err(_) => continue,
        };

        for file_entry in sub_entries.flatten() {
            let file_name = file_entry.file_name();
            let file_name_str = match file_name.to_str() {
                Some(s) => s,
                None => continue,
            };

            // Loose object filenames are the object id minus its 2 char directory prefix
            if file_name_str.len() != loose_name_len
                || !file_name_str.chars().all(|c| c.is_ascii_hexdigit())
            {
                continue;
            }

            let hex = format!("{}{}", dir_name_str, file_name_str);
            let oid = match parse_oid(&repo, &hex) {
                Ok(o) => o,
                Err(_) => continue,
            };

            if let Err(e) = odb.read_header(oid) {
                let msg = e.message().to_lowercase();
                if msg.contains("failed to parse loose object") {
                    let _ = fs::remove_file(file_entry.path());
                    pruned += 1;
                }
            }
        }
    }

    if pruned > 0 {
        let _ = odb.refresh();
    }

    Ok(())
}

pub async fn create_branch_from_commit(
    path_string: &String,
    new_branch_name: &String,
    commit_sha: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::CreateBranchFromCommit,
        format!(
            "Creating new branch '{}' from commit '{}'",
            new_branch_name,
            &commit_sha[..7.min(commit_sha.len())]
        ),
    );

    let repo = swl!(Repository::open(Path::new(path_string)))?;

    let oid = swl!(parse_oid(&repo, commit_sha))?;
    let commit = swl!(repo.find_commit(oid))?;

    let new_branch = swl!(repo.branch(new_branch_name, &commit, false))?;

    _log(
        Arc::clone(&log_callback),
        LogType::CreateBranchFromCommit,
        format!("New branch '{}' created", new_branch_name),
    );

    let object = swl!(new_branch.get().peel(git2::ObjectType::Commit))?;

    let mut checkout_builder = git2::build::CheckoutBuilder::new();
    checkout_builder.force();

    tokio::task::block_in_place(|| swl!(repo.checkout_tree(&object, Some(&mut checkout_builder))))?;

    let refname = format!("refs/heads/{}", new_branch_name);
    swl!(repo.set_head(&refname))?;

    _log(
        Arc::clone(&log_callback),
        LogType::CreateBranchFromCommit,
        format!("Switched to new branch '{}'", new_branch_name),
    );

    Ok(())
}

pub async fn checkout_commit(
    path_string: &String,
    commit_sha: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::CheckoutCommit,
        format!(
            "Checking out commit '{}'",
            &commit_sha[..7.min(commit_sha.len())]
        ),
    );

    let repo = swl!(Repository::open(Path::new(path_string)))?;

    let oid = swl!(parse_oid(&repo, commit_sha))?;
    let commit = swl!(repo.find_commit(oid))?;
    let object = commit.as_object();

    let mut checkout_builder = git2::build::CheckoutBuilder::new();
    checkout_builder.force();

    tokio::task::block_in_place(|| swl!(repo.checkout_tree(object, Some(&mut checkout_builder))))?;

    swl!(repo.set_head_detached(oid))?;

    _log(
        Arc::clone(&log_callback),
        LogType::CheckoutCommit,
        format!("HEAD is now at {}", &commit_sha[..7.min(commit_sha.len())]),
    );

    Ok(())
}

pub async fn create_tag(
    path_string: &String,
    tag_name: &String,
    commit_sha: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::CreateTag,
        format!(
            "Creating tag '{}' on commit '{}'",
            tag_name,
            &commit_sha[..7.min(commit_sha.len())]
        ),
    );

    let repo = swl!(Repository::open(Path::new(path_string)))?;

    let oid = swl!(parse_oid(&repo, commit_sha))?;
    let commit = swl!(repo.find_commit(oid))?;

    swl!(repo.tag_lightweight(tag_name, commit.as_object(), false))?;

    _log(
        Arc::clone(&log_callback),
        LogType::CreateTag,
        format!("Tag '{}' created", tag_name),
    );

    Ok(())
}

pub async fn revert_commit(
    path_string: &String,
    commit_sha: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::RevertCommit,
        format!(
            "Reverting commit '{}'",
            &commit_sha[..7.min(commit_sha.len())]
        ),
    );

    let repo = swl!(Repository::open(Path::new(path_string)))?;

    let oid = swl!(parse_oid(&repo, commit_sha))?;
    let commit = swl!(repo.find_commit(oid))?;

    swl!(repo.revert(&commit, None))?;

    let mut index = swl!(repo.index())?;
    let tree_oid = swl!(index.write_tree())?;
    let tree = swl!(repo.find_tree(tree_oid))?;

    let signature = swl!(repo.signature())?;
    let head_commit = swl!(repo.head()?.peel_to_commit())?;

    let message = format!("Revert \"{}\"", commit.message().unwrap_or("").trim());

    swl!(repo.commit(
        Some("HEAD"),
        &signature,
        &signature,
        &message,
        &tree,
        &[&head_commit],
    ))?;

    _log(
        Arc::clone(&log_callback),
        LogType::RevertCommit,
        format!(
            "Reverted commit '{}'",
            &commit_sha[..7.min(commit_sha.len())]
        ),
    );

    Ok(())
}

pub async fn amend_commit(
    path_string: &String,
    new_message: &String,
    author_name: Option<String>,
    author_email: Option<String>,
    commit_signing_credentials: Option<(String, String)>,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::AmendCommit,
        "Amending commit message".to_string(),
    );

    let repo = swl!(Repository::open(Path::new(path_string)))?;

    let head_commit = swl!(repo.head()?.peel_to_commit())?;
    let tree = swl!(head_commit.tree())?;
    let parents: Vec<git2::Commit> = head_commit.parents().collect();
    let parent_refs: Vec<&git2::Commit> = parents.iter().collect();

    let signature = if let (Some(name), Some(email)) = (&author_name, &author_email) {
        let sig = repo.signature()?;
        git2::Signature::new(name, email, &sig.when())?
    } else {
        repo.signature()?
    };

    let new_oid = commit(
        &repo,
        None,
        &signature,
        new_message,
        &tree,
        &parent_refs,
        commit_signing_credentials,
        &log_callback,
    )?;

    if let Ok(mut head) = repo.head() {
        swl!(head.set_target(new_oid, new_message))?;
    }

    _log(
        Arc::clone(&log_callback),
        LogType::AmendCommit,
        "Commit message amended".to_string(),
    );

    Ok(())
}

pub async fn undo_commit(
    path_string: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::UndoCommit,
        "Undoing last commit (soft reset)".to_string(),
    );

    let repo = swl!(Repository::open(Path::new(path_string)))?;

    let head_commit = swl!(repo.head()?.peel_to_commit())?;

    if head_commit.parent_count() == 0 {
        return Err(git2::Error::from_str("Cannot undo the initial commit"));
    }

    let parent = swl!(head_commit.parent(0))?;
    swl!(repo.reset(parent.as_object(), ResetType::Soft, None))?;

    _log(
        Arc::clone(&log_callback),
        LogType::UndoCommit,
        "Commit undone — changes remain staged".to_string(),
    );

    Ok(())
}

pub async fn reset_to_commit(
    path_string: &String,
    commit_sha: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::ResetToCommit,
        format!(
            "Resetting to commit '{}'",
            &commit_sha[..7.min(commit_sha.len())]
        ),
    );

    let repo = swl!(Repository::open(Path::new(path_string)))?;

    let oid = swl!(parse_oid(&repo, commit_sha))?;
    let commit = swl!(repo.find_commit(oid))?;

    swl!(repo.reset(commit.as_object(), ResetType::Hard, None))?;

    _log(
        Arc::clone(&log_callback),
        LogType::ResetToCommit,
        format!(
            "Reset to commit '{}'",
            &commit_sha[..7.min(commit_sha.len())]
        ),
    );

    Ok(())
}

pub async fn cherry_pick_commit(
    path_string: &String,
    commit_sha: &String,
    target_branch: &String,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::CherryPickCommit,
        format!(
            "Cherry-picking commit '{}' onto '{}'",
            &commit_sha[..7.min(commit_sha.len())],
            target_branch
        ),
    );

    let repo = swl!(Repository::open(Path::new(path_string)))?;

    // Switch to target branch if it differs from current
    let current_branch = get_branch_name_priv(&repo);
    if current_branch.as_deref() != Some(target_branch.as_str()) {
        let branch = swl!(repo.find_branch(target_branch, git2::BranchType::Local))?;
        let object = swl!(branch.get().peel(git2::ObjectType::Commit))?;

        let mut checkout_builder = git2::build::CheckoutBuilder::new();
        checkout_builder.force();

        tokio::task::block_in_place(|| {
            swl!(repo.checkout_tree(&object, Some(&mut checkout_builder)))
        })?;
        swl!(repo.set_head(&format!("refs/heads/{}", target_branch)))?;
    }

    let oid = swl!(parse_oid(&repo, commit_sha))?;
    let commit = swl!(repo.find_commit(oid))?;

    swl!(repo.cherrypick(&commit, None))?;

    let mut index = swl!(repo.index())?;

    if index.has_conflicts() {
        _log(
            Arc::clone(&log_callback),
            LogType::CherryPickCommit,
            "Cherry-pick produced conflicts — resolve them before committing".to_string(),
        );
        return Ok(());
    }

    let tree_oid = swl!(index.write_tree())?;
    let tree = swl!(repo.find_tree(tree_oid))?;

    let signature = swl!(repo.signature())?;
    let head_commit = swl!(repo.head()?.peel_to_commit())?;

    let message = commit.message().unwrap_or("").trim().to_string();

    swl!(repo.commit(
        Some("HEAD"),
        &signature,
        &signature,
        &message,
        &tree,
        &[&head_commit],
    ))?;

    swl!(repo.cleanup_state())?;

    _log(
        Arc::clone(&log_callback),
        LogType::CherryPickCommit,
        format!(
            "Cherry-picked commit '{}' onto '{}'",
            &commit_sha[..7.min(commit_sha.len())],
            target_branch
        ),
    );

    Ok(())
}

pub async fn squash_commits(
    path_string: &String,
    oldest_commit_sha: &String,
    squash_message: &String,
    commit_signing_credentials: Option<(String, String)>,
    log: impl Fn(LogType, String) -> DartFnFuture<()> + Send + Sync + 'static,
) -> Result<(), git2::Error> {
    let log_callback = Arc::new(log);

    _log(
        Arc::clone(&log_callback),
        LogType::SquashCommits,
        format!(
            "Squashing commits from '{}' to HEAD",
            &oldest_commit_sha[..7.min(oldest_commit_sha.len())]
        ),
    );

    let repo = swl!(Repository::open(Path::new(path_string)))?;

    let oldest_oid = swl!(parse_oid(&repo, oldest_commit_sha))?;
    let oldest_commit = swl!(repo.find_commit(oldest_oid))?;

    if oldest_commit.parent_count() == 0 {
        return Err(git2::Error::from_str(
            "Cannot squash: oldest selected commit has no parent",
        ));
    }

    let parent_commit = swl!(oldest_commit.parent(0))?;

    // Soft reset to parent — keeps all changes staged
    swl!(repo.reset(parent_commit.as_object(), ResetType::Soft, None))?;

    let mut index = swl!(repo.index())?;
    let tree_oid = swl!(index.write_tree())?;
    let tree = swl!(repo.find_tree(tree_oid))?;

    let signature = swl!(repo.signature())?;

    commit(
        &repo,
        Some("HEAD"),
        &signature,
        squash_message,
        &tree,
        &[&parent_commit],
        commit_signing_credentials,
        &log_callback,
    )?;

    _log(
        Arc::clone(&log_callback),
        LogType::SquashCommits,
        format!(
            "Squashed commits from '{}' to HEAD into one commit",
            &oldest_commit_sha[..7.min(oldest_commit_sha.len())]
        ),
    );

    Ok(())
}
