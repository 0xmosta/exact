use super::super::system::store_snapshot;
use super::*;
use ibex2::kv::KvStore as _;

const CHILD: &str = "EXACT_LINUX_STORE_WRITER_TEST";

/// How many commits the writer may start (`None`: any), how many it has, and how many it has written: a test steps
/// it one commit at a time.
static STEPS: (Mutex<(Option<usize>, usize, usize)>, Condvar) =
    (Mutex::new((None, 0, 0)), Condvar::new());

/// The writer, before each commit: waits for the test to let it start one more.
pub(super) fn step() {
    let (lock, moved) = &STEPS;
    let mut steps = lock.lock().unwrap_or_else(|e| e.into_inner());
    while steps.0.is_some_and(|allowed| steps.1 >= allowed) {
        steps = moved.wait(steps).unwrap_or_else(|e| e.into_inner());
    }
    steps.1 += 1;
}

/// The writer, after each commit's files.
pub(super) fn finished() {
    let (lock, moved) = &STEPS;
    lock.lock().unwrap_or_else(|e| e.into_inner()).2 += 1;
    moved.notify_all();
}

/// Lets the writer start up to `allowed` commits in all (`None`: any).
fn allow(allowed: Option<usize>) {
    let (lock, moved) = &STEPS;
    lock.lock().unwrap().0 = allowed;
    moved.notify_all();
}

/// Waits until the writer has written `n` commits' files.
fn written(n: usize) {
    let (lock, moved) = &STEPS;
    let steps = lock.lock().unwrap();
    let waited = moved
        .wait_timeout_while(steps, Duration::from_secs(10), |s| s.2 < n)
        .unwrap()
        .1;
    assert!(!waited.timed_out(), "the writer never wrote {n} commits");
}

/// Runs test `name` again in a child of its own, with a home of its own (the writer is the process's, and the store
/// is found from the environment); the child's output.
fn child(name: &str, home: &std::path::Path, extra: &[(&str, &str)]) -> std::process::Output {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", &format!("host::store_writer::tests::{name}")])
        .env(CHILD, "1")
        .env("HOME", home)
        .env("XDG_DATA_HOME", home)
        .env_remove("EXACT_AGENT")
        .env_remove("EXACT_AGENT_STORAGE")
        .env_remove("EXACT_STORE");
    for (key, value) in extra {
        command.env(key, value);
    }
    command.output().unwrap()
}

/// [`child`], with a home made for it and taken away after, passing when the child does: whether this is the child.
fn in_child(name: &str) -> bool {
    if std::env::var_os(CHILD).is_some() {
        return true;
    }
    let home = std::env::temp_dir().join(format!(
        "exact-painted-store-writer-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let output = child(name, &home, &[]);
    let _ = std::fs::remove_dir_all(&home);
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    false
}

fn write(name: &str, value: Option<&str>) -> exact_runner::StoreWrite {
    exact_runner::StoreWrite {
        durable: false,
        name: name.into(),
        value: value.map(|v| v.as_bytes().to_vec()),
    }
}

/// What app `app`'s kept answer `key` is on disk now, read straight from the files (no drain).
fn on_disk(app: &str, key: &str) -> Option<String> {
    on_disk_at(&crate::picker::store_root(app).unwrap().unwrap(), key)
}

/// What the kept answer `key` is in store root `root` now.
fn on_disk_at(root: &std::path::Path, key: &str) -> Option<String> {
    let kv = ibex2::kv::FileStore::new(root.join("kv"));
    kv.get("exact.kept", key)
        .unwrap()
        .map(|v| String::from_utf8(v).unwrap())
}

/// Makes app `app`'s kept answers unwritable (their scope's directory a file), or writable again.
fn block_kept(app: &str, blocked: bool) {
    let kv = crate::picker::store_root(app).unwrap().unwrap().join("kv");
    let scope = kv.join("exact.kept");
    if blocked {
        std::fs::create_dir_all(&kv).unwrap();
        let _ = std::fs::remove_dir_all(&scope);
        std::fs::write(&scope, "in the way").unwrap();
    } else {
        std::fs::remove_file(&scope).unwrap();
    }
}

/// The commits are written in turn, each as one `flush`, never merged: with the writer let through one commit at a
/// time, the first commit's keys are on disk together before the second's value of a shared key, and nothing is on
/// disk while the writer is held (each commit returned at once, and a drain times out).
#[test]
fn commits_are_written_one_at_a_time_in_order() {
    if !in_child("commits_are_written_one_at_a_time_in_order") {
        return;
    }
    let app = "test.exact.store-writer-order";
    allow(Some(0));
    assert!(submit(
        app,
        vec![
            write("exact.kept.a", Some("1")),
            write("exact.kept.b", Some("1"))
        ]
    )
    .is_empty());
    assert!(submit(app, vec![write("exact.kept.a", Some("2"))]).is_empty());
    assert!(!drain(Duration::from_millis(50)), "the writer is held");
    assert_eq!((on_disk(app, "a"), on_disk(app, "b")), (None, None));
    allow(Some(1));
    written(1);
    assert_eq!(
        (on_disk(app, "a").as_deref(), on_disk(app, "b").as_deref()),
        (Some("1"), Some("1")),
        "the first commit alone"
    );
    allow(None);
    assert!(drain(Duration::from_secs(10)));
    assert_eq!(
        (on_disk(app, "a").as_deref(), on_disk(app, "b").as_deref()),
        (Some("2"), Some("1"))
    );
}

/// A boot in this process (its snapshot) reads every value committed before it, the snapshot waiting for the writer
/// itself; the values are in the runner's store all along, so nothing else reads the files.
#[test]
fn a_boot_reads_back_every_write_committed_before_it() {
    if !in_child("a_boot_reads_back_every_write_committed_before_it") {
        return;
    }
    let app = "test.exact.store-writer-boot";
    for value in ["1", "2", "3"] {
        assert!(submit(app, vec![write("exact.state.count", Some(value))]).is_empty());
    }
    let snapshot = store_snapshot(app, false);
    assert!(
        snapshot.contains(&("exact.state.count".into(), b"3".to_vec())),
        "{snapshot:?}"
    );
    assert!(submit(app, vec![write("exact.state.count", None)]).is_empty());
    assert!(!store_snapshot(app, false)
        .iter()
        .any(|(name, _)| name == "exact.state.count"));
}

/// A commit with nothing to write, made while a commit that will fail is still being written, still has it tried
/// again (as a commit on the committing thread did), and a drain tries a failed write once more before it says
/// the writes are done.
#[test]
fn a_failed_write_is_tried_again_by_the_next_commit_and_by_a_drain() {
    if !in_child("a_failed_write_is_tried_again_by_the_next_commit_and_by_a_drain") {
        return;
    }
    let app = "test.exact.store-writer-retry";
    block_kept(app, true);
    allow(Some(0));
    assert!(submit(app, vec![write("exact.kept.k", Some("v"))]).is_empty());
    // The empty commit comes while the first is still to be written: its retry is queued all the same.
    assert!(submit(app, Vec::new()).is_empty());
    allow(Some(1));
    written(1);
    block_kept(app, false);
    allow(None);
    // (No drain: the empty commit's own retry, the writer's second commit.)
    written(2);
    assert_eq!(
        on_disk(app, "k").as_deref(),
        Some("v"),
        "the empty commit's retry wrote it"
    );
    // A failure with no commit after it: the drain tries it once more.
    block_kept(app, true);
    let warned = submit(app, vec![write("exact.kept.k", Some("w"))]);
    assert_eq!(
        warned.len(),
        1,
        "the first failure's warning, logged by this commit: {warned:?}"
    );
    written(3);
    block_kept(app, false);
    assert!(drain(Duration::from_secs(10)));
    assert_eq!(
        on_disk(app, "k").as_deref(),
        Some("w"),
        "the drain's retry wrote it"
    );
}

/// A failed write's warning goes to its own app's next commit, never another app's.
#[test]
fn a_warning_is_logged_by_its_own_app() {
    if !in_child("a_warning_is_logged_by_its_own_app") {
        return;
    }
    let (failing, other) = ("test.exact.store-writer-a", "test.exact.store-writer-b");
    block_kept(failing, true);
    assert!(submit(failing, vec![write("exact.kept.k", Some("v"))]).is_empty());
    assert!(drain(Duration::from_secs(10)));
    assert!(
        submit(other, vec![write("exact.kept.k", Some("v"))]).is_empty(),
        "not the other app's"
    );
    let warned = submit(failing, Vec::new());
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert!(
        warned[0].starts_with("store exact.kept.k failed:"),
        "{warned:?}"
    );
    block_kept(failing, false);
    assert!(drain(Duration::from_secs(10)));
    assert_eq!(on_disk(failing, "k").as_deref(), Some("v"));
}

/// What a commit wrote before the activity paused survives a kill right after: the pause drains the writer
/// (`Native.storeDrain`), and the child then ends at once, with no exit handler of its own.
#[cfg(unix)]
#[test]
fn a_kill_after_the_drain_keeps_every_write_committed_before_it() {
    let name = "a_kill_after_the_drain_keeps_every_write_committed_before_it";
    let app = "test.exact.store-writer-kill";
    if std::env::var_os(CHILD).is_none() {
        let home = std::env::temp_dir().join(format!(
            "exact-painted-store-writer-{}-kill",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let killed = child(name, &home, &[]);
        use std::os::unix::process::ExitStatusExt as _;
        assert_eq!(
            killed.status.signal(),
            Some(6),
            "the first child ends by abort: {}",
            String::from_utf8_lossy(&killed.stderr)
        );
        let next = child(name, &home, &[("EXACT_LINUX_STORE_WRITER_READ", "1")]);
        let _ = std::fs::remove_dir_all(&home);
        assert!(
            next.status.success(),
            "{}{}",
            String::from_utf8_lossy(&next.stdout),
            String::from_utf8_lossy(&next.stderr)
        );
        return;
    }
    if std::env::var_os("EXACT_LINUX_STORE_WRITER_READ").is_some() {
        // The next process: every value is there.
        for i in 0..50 {
            assert_eq!(on_disk(app, &format!("k{i}")), Some(format!("v{i}")));
        }
        return;
    }
    for i in 0..50 {
        assert!(submit(
            app,
            vec![write(&format!("exact.kept.k{i}"), Some(&format!("v{i}")))]
        )
        .is_empty());
    }
    assert!(drain(Duration::from_secs(10)));
    // As Android's kill after onStop: no unwinding, no destructors, no flush of anything else.
    std::process::abort();
}

/// An empty commit made where the environment says something else than a retry already queued (the store found
/// again after it could not be) is queued too, not folded into that retry; and a drain's retry goes to where the
/// app's last commit went, not where the environment says by then.
#[cfg(unix)]
#[test]
fn a_retry_goes_where_its_commit_said() {
    if !in_child("a_retry_goes_where_its_commit_said") {
        return;
    }
    let app = "test.exact.store-writer-roots";
    let home = std::env::var_os("HOME").unwrap();
    let root = crate::picker::store_root(app).unwrap().unwrap();
    block_kept(app, true);
    allow(Some(0));
    assert!(submit(app, vec![write("exact.kept.k", Some("v"))]).is_empty());
    // A commit while no store can be found (its retry fails), then one with the store found again.
    std::env::remove_var("HOME");
    std::env::remove_var("XDG_DATA_HOME");
    assert!(submit(app, Vec::new()).is_empty());
    std::env::set_var("HOME", &home);
    std::env::set_var("XDG_DATA_HOME", &home);
    assert!(submit(app, Vec::new()).is_empty());
    allow(Some(2));
    written(2);
    block_kept(app, false);
    allow(None);
    // (No drain: the third commit, the store found again, is the one that writes it.)
    written(3);
    assert_eq!(on_disk(app, "k").as_deref(), Some("v"));
    // A failure, then the environment names another store before the drain: its retry still goes to the first.
    block_kept(app, true);
    assert!(drain(Duration::from_secs(10)));
    // (The first part's failures are logged by this commit.)
    submit(app, vec![write("exact.kept.k", Some("w"))]);
    written(4);
    block_kept(app, false);
    let elsewhere = std::path::Path::new(&home).join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::env::set_var("HOME", &elsewhere);
    std::env::set_var("XDG_DATA_HOME", &elsewhere);
    assert!(drain(Duration::from_secs(10)));
    assert_eq!(
        on_disk_at(&root, "k").as_deref(),
        Some("w"),
        "written where its commit said"
    );
    assert_eq!(
        on_disk(app, "k"),
        None,
        "not where the environment says now"
    );
}

/// A boot's wait tries a failed write once in all, however many of its 5 s rounds pass: a retry already taken is
/// not taken again.
#[test]
fn a_drain_that_already_retried_does_not_retry_again() {
    if !in_child("a_drain_that_already_retried_does_not_retry_again") {
        return;
    }
    let app = "test.exact.store-writer-once";
    block_kept(app, true);
    assert!(submit(app, vec![write("exact.kept.k", Some("v"))]).is_empty());
    written(1);
    block_kept(app, false);
    assert!(drain_retrying(Duration::from_secs(10), &mut true));
    assert_eq!(on_disk(app, "k"), None, "no second retry");
    assert!(drain_retrying(Duration::from_secs(10), &mut false));
    assert_eq!(on_disk(app, "k").as_deref(), Some("v"), "the one retry");
}

fn secret_lease(app: &str) -> std::sync::Arc<dyn exact_runner::SecretLease> {
    let shared = super::super::system::shared_secrets(app, "secret.keep token").unwrap();
    acquire_secret(&*shared, "token")
}

fn acquire_secret(
    shared: &dyn exact_runner::SharedSecrets,
    name: &str,
) -> std::sync::Arc<dyn exact_runner::SecretLease> {
    let (send, receive) = std::sync::mpsc::channel();
    let mut wait = shared.acquire(
        name,
        std::sync::Arc::new(move || {
            let _ = send.send(());
        }),
    );
    receive.recv_timeout(Duration::from_secs(5)).unwrap();
    let lease = wait.take().unwrap().unwrap();
    assert!(wait.take().is_none());
    lease
}

struct Data {
    app: String,
    grants: &'static str,
    shared: Option<std::sync::Arc<dyn exact_runner::SharedSecrets>>,
}
impl exact_runner::DataSource for Data {
    fn app_id(&self) -> &str {
        &self.app
    }
    fn grants(&self) -> &'static str {
        self.grants
    }
    fn query(
        &mut self,
        _: &str,
        _: &[exact_plan::Value],
    ) -> Result<exact_plan::Value, exact_runner::DataError> {
        unreachable!()
    }
    fn configure_secrets(
        &mut self,
        shared: std::sync::Arc<dyn exact_runner::SharedSecrets>,
    ) -> Result<(), exact_runner::DataError> {
        self.shared = Some(shared);
        Ok(())
    }
}

fn boot_secret_session(
    app: &str,
    grants: &'static str,
) -> std::sync::Arc<dyn exact_runner::SharedSecrets> {
    let host = boot_session(app, grants);
    host.runner().data_ref().shared.clone().unwrap()
}

/// App `app` booted with `grants`, from the store it has.
fn boot_session(app: &str, grants: &'static str) -> super::super::Host<Data> {
    let plan = contract::compile("component App\n  view\n    text \"ready\"\n").unwrap();
    let (host, error) = super::super::Host::boot(
        &plan.encode(),
        Data {
            app: app.into(),
            grants,
            shared: None,
        },
        Box::new(exact_kernel::MonospaceMeasurer::default()),
        100.,
        100.,
    )
    .unwrap();
    assert!(error.is_none(), "{error:?}");
    host
}

/// A kept answer past the read budget is forgotten at boot as a read one
/// is: here the plan reads none, so the boot forgets them all.
#[test]
fn a_boot_forgets_the_kept_answers_past_its_read_budget() {
    if !in_child("a_boot_forgets_the_kept_answers_past_its_read_budget") {
        return;
    }
    let app = "test.exact.store-writer-unread";
    let big = "x".repeat(exact_runner::Store::KEPT_TOTAL_BYTES / 2 + 1);
    let kept: Vec<_> = (["a", "b", "c"].iter())
        .map(|key| write(&format!("exact.kept.{key}"), Some(&big)))
        .collect();
    assert!(submit(app, kept).is_empty());
    assert!(drain(Duration::from_secs(10)));
    let (snapshot, unread) = super::super::system::store_read(app, "", false).unwrap();
    assert_eq!((snapshot.len(), unread.len()), (1, 2), "one fits");
    // The boot's writes go with its first commit.
    let mut host = boot_session(app, "secret.keep token");
    assert_eq!(host.commit(&[], None), None);
    assert!(drain(Duration::from_secs(10)));
    let left: Vec<_> = (["a", "b", "c"].iter())
        .filter(|key| on_disk(app, key).is_some())
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[cfg(unix)]
#[test]
fn shared_secret_sessions_enforce_their_own_grants_in_one_app_namespace() {
    if !in_child("shared_secret_sessions_enforce_their_own_grants_in_one_app_namespace") {
        return;
    }
    let app = "test.exact.secret-grants";
    let first = boot_secret_session(app, "secret.keep token\nsecret.keep shared");
    let second = boot_secret_session(app, "secret.keep other\nsecret.keep shared");
    for (owner, restricted, name, replacement) in [
        (&first, &second, "token", Some("x")),
        (&second, &first, "other", None),
    ] {
        let lease = acquire_secret(&**owner, name);
        assert_eq!(lease.read(), Ok(None));
        lease.write(Some("kept")).unwrap();
        assert_eq!(lease.read(), Ok(Some("kept".into())));
        lease.write(None).unwrap();
        assert_eq!(lease.read(), Ok(None));
        lease.write(Some("kept")).unwrap();
        lease.finish().unwrap();
        drop(lease);
        let lease = acquire_secret(&**owner, name);
        assert_eq!(lease.read(), Ok(Some("kept".into())));
        lease.finish().unwrap();
        drop(lease);
        let denied = acquire_secret(&**restricted, name);
        assert_eq!(denied.read(), Err("denied: secret.keep".into()));
        assert_eq!(denied.write(replacement), Err("denied: secret.keep".into()));
        drop(denied);
        let lease = acquire_secret(&**owner, name);
        assert_eq!(lease.read(), Ok(Some("kept".into())));
        let denied = acquire_secret(&**restricted, name);
        assert_eq!(denied.read(), Err("denied: secret.keep".into()));
        assert_eq!(denied.begin_effect(), Err("denied: secret.keep".into()));
        assert_eq!(denied.write(replacement), Err("denied: secret.keep".into()));
        assert_eq!(denied.finish(), Err("denied: secret.keep".into()));
        drop(denied);
        lease.finish().unwrap();
        drop(lease);
        assert_eq!(
            acquire_secret(&**owner, name).read(),
            Ok(Some("kept".into()))
        );
    }
    let lease = acquire_secret(&*first, "shared");
    lease.write(Some("first")).unwrap();
    lease.finish().unwrap();
    drop(lease);
    let lease = acquire_secret(&*second, "shared");
    assert_eq!(lease.read(), Ok(Some("first".into())));
    lease.write(Some("second")).unwrap();
    lease.finish().unwrap();
    drop(lease);
    assert_eq!(
        acquire_secret(&*first, "shared").read(),
        Ok(Some("second".into()))
    );
}

#[cfg(unix)]
#[test]
fn shared_secret_denial_preserves_pending_writes() {
    if !in_child("shared_secret_denial_preserves_pending_writes") {
        return;
    }
    let app = "test.exact.secret-denial-queue";
    let owner = boot_secret_session(app, "secret.keep token");
    let restricted = boot_secret_session(app, "secret.keep other");
    allow(Some(0));
    submit(app, vec![write("token", Some("queued"))]);
    let denied = acquire_secret(&*restricted, "token");
    assert_eq!(denied.read(), Err("denied: secret.keep".into()));
    drop(denied);
    allow(None);
    assert!(drain(Duration::from_secs(5)));
    assert_eq!(
        acquire_secret(&*owner, "token").read(),
        Ok(Some("queued".into()))
    );
}

#[test]
fn shared_secret_memory_session_denies_names_outside_its_grants() {
    let shared = boot_secret_session("", "secret.keep token");
    let allowed = acquire_secret(&*shared, "token");
    assert_eq!(allowed.read(), Ok(None));
    allowed.write(Some("kept")).unwrap();
    allowed.finish().unwrap();
    for (name, value) in [("other", Some("x")), ("absent", None)] {
        let denied = acquire_secret(&*shared, name);
        assert_eq!(denied.read(), Err("denied: secret.keep".into()));
        assert_eq!(denied.write(value), Err("denied: secret.keep".into()));
        assert_eq!(denied.begin_effect(), Err("denied: secret.keep".into()));
        assert_eq!(denied.finish(), Err("denied: secret.keep".into()));
    }
}

#[test]
fn shared_secret_fences_a_commit_before_the_writer_admits_it() {
    if !in_child("shared_secret_fences_a_commit_before_the_writer_admits_it") {
        return;
    }
    let app = "test.exact.secret-queue";
    allow(Some(0));
    submit(app, vec![write("token", Some("old"))]);
    let lease = secret_lease(app);
    lease.write(Some("rotated")).unwrap();
    lease.finish().unwrap();
    drop(lease);
    allow(None);
    assert!(drain(Duration::from_secs(5)));
    let file = crate::picker::secret_root(app)
        .unwrap()
        .unwrap()
        .join("secrets/token");
    assert_eq!(std::fs::read_to_string(file).unwrap(), "rotated");
}

#[test]
fn shared_secret_discards_failed_retries_and_durable_envelopes() {
    if !in_child("shared_secret_discards_failed_retries_and_durable_envelopes") {
        return;
    }
    let app = "test.exact.secret-retry";
    let file = crate::picker::secret_root(app)
        .unwrap()
        .unwrap()
        .join("secrets/token");
    std::fs::create_dir_all(&file).unwrap();
    allow(Some(1));
    submit(app, vec![write("token", Some("old"))]);
    written(1);
    std::fs::remove_dir(&file).unwrap();
    let lease = secret_lease(app);
    lease.write(Some("rotated")).unwrap();
    lease.finish().unwrap();
    drop(lease);
    allow(None);
    assert!(drain(Duration::from_secs(5)));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "rotated");
    let mut persisted = write("token", Some("must not replay"));
    persisted.durable = true;
    submit(app, vec![persisted]);
    assert!(drain(Duration::from_secs(5)));
    assert_eq!(std::fs::read_to_string(file).unwrap(), "rotated");
}

#[test]
fn shared_secret_memory_session_reads_ordinary_writes_and_carried_values() {
    let session = super::super::system::SecretSession::new("", "secret.keep token").unwrap();
    session.seed(vec![("token".into(), b"carried".to_vec())]);
    assert!(session
        .remember(&[write("token", Some("ordinary"))])
        .is_empty());
    let (send, receive) = std::sync::mpsc::channel();
    let mut wait = session.shared.acquire(
        "token",
        std::sync::Arc::new(move || {
            let _ = send.send(());
        }),
    );
    receive.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(
        wait.take().unwrap().unwrap().read().unwrap().as_deref(),
        Some("ordinary")
    );
}

#[cfg(windows)]
#[test]
fn windows_production_secrets_use_a_private_memory_coordinator() {
    if !in_child("windows_production_secrets_use_a_private_memory_coordinator") {
        return;
    }
    let app = "test.exact.windows-memory";
    assert!(crate::picker::secret_root(app).unwrap().is_none());
    let session = super::super::system::SecretSession::new(app, "secret.keep token").unwrap();
    assert!(session
        .remember(&[write("token", Some("ordinary"))])
        .is_empty());
    let (send, receive) = std::sync::mpsc::channel();
    let mut wait = session.shared.acquire(
        "token",
        std::sync::Arc::new(move || {
            let _ = send.send(());
        }),
    );
    receive.recv_timeout(Duration::from_secs(5)).unwrap();
    let lease = wait.take().unwrap().unwrap();
    assert_eq!(lease.read().unwrap().as_deref(), Some("ordinary"));
    lease.begin_effect().unwrap();
    lease.write(Some("rotated")).unwrap();
    lease.finish().unwrap();
}

/// Widget revision tokens advance asynchronously on partial batch success and
/// storage-only commits, never repeat even after marker deletion, and retry on
/// write failure.
#[test]
fn widget_revision_advances_uniquely_for_partial_and_storage_only_commits() {
    if !in_child("widget_revision_advances_uniquely_for_partial_and_storage_only_commits") {
        return;
    }
    let widget_dir = std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join("widgets");
    std::fs::create_dir_all(&widget_dir).unwrap();
    std::env::set_var("EXACT_WIDGET_STATE_DIR", &widget_dir);
    crate::snapshot::ensure_storage_observer();
    let read_rev = || -> Option<String> {
        std::fs::read_to_string(widget_dir.join("app-revision"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };

    // Clean idle queue: a WriteGuard-backed storage.fs write advances app-revision asynchronously.
    let g1 = exact_data::storage::WriteGuard::begin().expect("WriteGuard arms marker");
    g1.finish_async();
    assert!(drain(Duration::from_secs(10)));
    let rev1 = read_rev().expect("storage WriteGuard writes app-revision");

    // Deleting app-revision must never cause the next mutation to repeat rev1.
    std::fs::remove_file(widget_dir.join("app-revision")).unwrap();
    let g2 = exact_data::storage::WriteGuard::begin().expect("WriteGuard arms marker");
    g2.finish_async();
    assert!(drain(Duration::from_secs(10)));
    let rev2 = read_rev().expect("second storage WriteGuard writes fresh app-revision");
    assert_ne!(rev1, rev2, "revisions must never repeat after marker loss");

    // Partial batch failure (one key succeeds while another fails) still advances app-revision.
    let app = "test.exact.store-writer-partial-rev";
    block_kept(app, true);
    assert!(submit(
        app,
        vec![
            write("exact.state.session", Some("signed-out")),
            write("exact.kept.blocked", Some("fail")),
        ]
    )
    .is_empty());
    assert!(drain(Duration::from_secs(10)));
    let rev3 = read_rev().expect("partial batch success writes app-revision");
    assert_ne!(rev2, rev3);
    block_kept(app, false);

    // Revision write failure: fail closed by truncating app-revision (never deleting back to absent ""),
    // keep revision_dirty armed, and succeed on retry once the state directory is writable again.
    let blocked_dir =
        std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join("widgets-blocked");
    std::fs::write(&blocked_dir, b"not-a-dir").unwrap();
    std::env::set_var("EXACT_WIDGET_STATE_DIR", &blocked_dir);
    assert!(submit(
        "test.exact.store-writer-blocked-rev",
        vec![write("exact.state.blocked", Some("v"))]
    )
    .is_empty());
    assert!(
        !drain_clean(Duration::from_secs(10)),
        "drain_clean must fail closed when revision write stays pending"
    );
    // Restore writable directory; drain_clean retries the dirty revision write and advances rev.
    std::env::set_var("EXACT_WIDGET_STATE_DIR", &widget_dir);
    assert!(
        drain_clean(Duration::from_secs(10)),
        "drain_clean must succeed once revision dir is writable"
    );
    let rev4 =
        read_rev().expect("retry after transient revision write failure writes fresh app-revision");
    assert_ne!(rev3, rev4);

    // Direct secret-write revision failure (outside store_writer commits) also arms dirty state
    // so drain_clean stays fail-closed until the revision marker is retried and written cleanly.
    std::env::set_var("EXACT_WIDGET_STATE_DIR", &blocked_dir);
    assert!(!crate::snapshot::note_widget_store_write());
    assert!(
        !drain_clean(Duration::from_secs(10)),
        "drain_clean must fail closed after direct secret-write marker failure"
    );
    std::env::set_var("EXACT_WIDGET_STATE_DIR", &widget_dir);
    assert!(
        drain_clean(Duration::from_secs(10)),
        "drain_clean must retry and clear direct marker failure once writable"
    );
    let rev5 = read_rev().expect("retry after direct marker failure writes fresh app-revision");
    assert_ne!(rev4, rev5);

    // Invalidate-before-mutating off the commit thread: submit() does zero disk I/O on the
    // commit thread; the writer thread arms `store-write-pending` strictly BEFORE flushing to
    // disk, keeps it while any write is blocked/in-flight, and removes it only after advancing
    // `app-revision` once the write commits cleanly.
    let pending_path = widget_dir.join("store-write-pending");
    assert!(!pending_path.exists());
    let pending_app = "test.exact.store-writer-pending-order";
    block_kept(pending_app, true);
    allow(Some(0));
    assert!(submit(pending_app, vec![write("exact.kept.token", Some("a"))]).is_empty());
    assert!(
        !pending_path.exists(),
        "submit must not touch widget marker files synchronously on the commit thread"
    );
    allow(None);
    let fail_started = Instant::now();
    assert!(
        !drain_clean(Duration::from_secs(10)),
        "drain_clean stays false while write is blocked"
    );
    assert!(
        fail_started.elapsed() < Duration::from_secs(1),
        "drain_clean must fail fast after one retry on permanently failing store writes, not wait full timeout"
    );
    assert!(
        pending_path.exists(),
        "writer thread must arm store-write-pending before disk mutation and retain it while pending"
    );
    block_kept(pending_app, false);
    assert!(
        drain_clean(Duration::from_secs(10)),
        "drain_clean succeeds once blocked write retries cleanly"
    );
    assert!(
        !pending_path.exists(),
        "store-write-pending clears once app-revision advances after clean drain"
    );
    let rev6 = read_rev().expect("clean retry advances app-revision");
    assert_ne!(rev5, rev6);

    // Direct secret begin/end ordering: begin arms store-write-pending immediately; failed end
    // keeps it on disk and fails drain_clean closed until retried cleanly.
    assert!(crate::snapshot::begin_widget_store_write());
    assert!(pending_path.exists());
    assert!(!crate::snapshot::end_widget_store_write(false));
    assert!(pending_path.exists());
    assert!(drain_clean(Duration::from_secs(10)));
    assert!(!pending_path.exists());
    let rev7 = read_rev().expect("drain_clean recovers leftover store-write-pending");
    assert_ne!(rev6, rev7);

    // Stranded 0-byte app-revision (e.g. from crash during fallback init) self-heals on drain_clean.
    std::fs::write(widget_dir.join("app-revision"), b"").unwrap();
    assert!(read_rev().is_none());
    assert!(drain_clean(Duration::from_secs(10)));
    let rev8 = read_rev().expect("drain_clean repairs stranded 0-byte app-revision");
    assert_ne!(rev7, rev8);

    // exact_data::storage::WriteGuard arms store-write-pending before disk mutation and clears it
    // cleanly via finish_async() on the writer thread without blocking the commit thread.
    let guard = exact_data::storage::WriteGuard::begin().expect("WriteGuard arms marker");
    assert!(pending_path.exists());
    guard.finish_async();
    assert!(drain_clean(Duration::from_secs(10)));
    assert!(!pending_path.exists());
    let rev9 = read_rev().expect("WriteGuard finish_async advances app-revision");
    assert_ne!(rev8, rev9);

    // drain_clean(timeout) genuinely waits on WIDGET_STATE_CV for an active slow WriteGuard
    // rather than returning false immediately while the store queue is idle.
    let slow_guard = exact_data::storage::WriteGuard::begin().expect("slow WriteGuard arms marker");
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(60));
        slow_guard.finish(true);
    });
    assert!(
        drain_clean(Duration::from_secs(5)),
        "drain_clean must wait for an active WriteGuard to finish within timeout"
    );
    releaser.join().unwrap();
    assert!(!pending_path.exists());
    let rev10 = read_rev().expect("slow WriteGuard advances app-revision");
    assert_ne!(rev9, rev10);

    // Unwritable widget dir with an intact non-empty app-revision MUST refuse disk mutations
    // rather than writing store/secret files while the stale revision remains readable.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let locked_dir =
            std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join("widgets-locked");
        std::fs::create_dir_all(&locked_dir).unwrap();
        let locked_rev = locked_dir.join("app-revision");
        std::fs::write(&locked_rev, b"intact-token").unwrap();
        std::fs::set_permissions(&locked_rev, std::fs::Permissions::from_mode(0o400)).unwrap();
        std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        if std::fs::OpenOptions::new()
            .write(true)
            .open(&locked_rev)
            .is_err()
        {
            std::env::set_var("EXACT_WIDGET_STATE_DIR", &locked_dir);
            assert!(
                !crate::snapshot::begin_widget_store_write(),
                "begin must return false when neither pending marker nor revision truncation succeeds"
            );
            assert!(
                exact_data::storage::WriteGuard::begin().is_err(),
                "WriteGuard::begin must refuse storage mutation when widget markers cannot be armed"
            );
            let guarded_app = "test.exact.store-writer-refuse-on-unarmed";
            assert!(submit(
                guarded_app,
                vec![write("exact.kept.guarded", Some("secret"))]
            )
            .is_empty());
            assert!(!drain_clean(Duration::from_secs(10)));
            assert_eq!(
                on_disk(guarded_app, "guarded"),
                None,
                "store write must NOT mutate disk when widget invalidation marker cannot be armed"
            );
            std::env::set_var("EXACT_WIDGET_STATE_DIR", &widget_dir);
            assert!(drain_clean(Duration::from_secs(10)));
            assert_eq!(
                on_disk(guarded_app, "guarded").as_deref(),
                Some("secret"),
                "deferred store write flushes once widget marker dir becomes writable"
            );
        }
        std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(&locked_rev, std::fs::Permissions::from_mode(0o600)).unwrap();
        let _ = std::fs::remove_dir_all(&locked_dir);
    }

    // Partial-batch revision bump MUST establish store-write-pending before replacing a
    // 0-byte fallback app-revision so widgets stay fail-closed while retries remain.
    std::fs::write(widget_dir.join("app-revision"), b"").unwrap();
    let _ = std::fs::remove_file(&pending_path);
    assert!(crate::snapshot::bump_widget_revision_keep_pending());
    assert!(
        pending_path.exists(),
        "bump_widget_revision_keep_pending must create store-write-pending before restoring non-empty app-revision"
    );
    assert!(drain_clean(Duration::from_secs(10)));
    assert!(!pending_path.exists());

    // When rename fails on an existing writable app-revision in a read-only dir,
    // truncating the existing marker leaves it 0-byte (fail-closed), never leaving stale token.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let ro_dir = std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join("widgets-ro");
        std::fs::create_dir_all(&ro_dir).unwrap();
        let marker = ro_dir.join("app-revision");
        std::fs::write(&marker, b"stale-token").unwrap();
        std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        if std::fs::File::create(ro_dir.join(".probe")).is_err() {
            assert!(!crate::snapshot::note_widget_store_write_in(&ro_dir));
            let after = std::fs::read(&marker).expect("marker must stay present on failure");
            assert!(
                after.is_empty(),
                "failed write must truncate marker to 0 bytes, not leave stale token"
            );
        }
        std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let _ = std::fs::remove_dir_all(&ro_dir);
    }

    // Picker startup cleanup of existing app:/tmp/picked or app:/tmp/shared wraps removal in
    // the widget write guard so widgets invalidate deleted temporary images.
    let landing_root =
        std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join("landing-tmp");
    let picked = landing_root.join("picked");
    std::fs::create_dir_all(&picked).unwrap();
    std::fs::write(picked.join("photo.png"), b"png").unwrap();
    let rev_before_cleanup =
        std::fs::read_to_string(widget_dir.join("app-revision")).unwrap_or_default();
    crate::picker::empty_landings_below(&landing_root, 1);
    assert!(
        !picked.exists(),
        "empty_landings_below must remove picked dir"
    );
    let rev_after_cleanup =
        std::fs::read_to_string(widget_dir.join("app-revision")).unwrap_or_default();
    assert!(
        !rev_after_cleanup.is_empty() && rev_after_cleanup != rev_before_cleanup,
        "emptying existing app:/tmp/picked must advance app-revision ({rev_before_cleanup} -> {rev_after_cleanup})"
    );
    assert!(!pending_path.exists());
    let _ = std::fs::remove_dir_all(&landing_root);
    let _ = std::fs::remove_file(&blocked_dir);
}
