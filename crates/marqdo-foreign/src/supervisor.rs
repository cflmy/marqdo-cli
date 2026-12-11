//! Shared bounded process supervisor (ADR-0078).
//!
//! One implementation serves both Foreign kernels and the `process.*` host
//! operations. It starts the child by direct `argv` (never a shell), drains
//! stdout and stderr concurrently from spawn, enforces one combined output
//! budget while reading, writes stdin on its own thread, enforces a monotonic
//! deadline, and terminates the child **and its process group** on Unix.
//!
//! This is process isolation, not a security sandbox: the child runs with the
//! invoking user's OS privileges.

use std::ffi::{OsStr, OsString};
use std::io::{self, Read, Write};
#[cfg(windows)]
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Polling interval while supervising a child.
const POLL_INTERVAL: Duration = Duration::from_millis(2);

/// How long to wait for pipe readers after the direct child was reaped. A
/// grandchild that inherited the pipes must not hang the host.
const READER_GRACE: Duration = Duration::from_secs(2);

/// What to do when the combined output budget is exhausted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverflowPolicy {
    /// Keep draining but discard further bytes and set the truncation flags.
    Truncate,
    /// Abort the child and report [`ProcessError::OutputTooLarge`].
    Fail,
}

/// Real terminal state of a supervised child.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Termination {
    /// Normal exit with the given code.
    Exited(i32),
    /// Terminated by the given Unix signal (Windows has no such state).
    Signaled(i32),
    /// The wall-clock deadline expired; the group was killed.
    TimedOut,
    /// A caller canceled the task; the group was killed.
    Canceled,
}

/// One bounded, terminal process result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessOutput {
    /// Real terminal state.
    pub termination: Termination,
    /// Captured stdout bytes (never containing discarded overflow).
    pub stdout: Vec<u8>,
    /// Captured stderr bytes.
    pub stderr: Vec<u8>,
    /// Whether stdout bytes were discarded at the combined budget.
    pub stdout_truncated: bool,
    /// Whether stderr bytes were discarded at the combined budget.
    pub stderr_truncated: bool,
    /// Measured wall-clock duration.
    pub duration: Duration,
}

impl ProcessOutput {
    /// Exit code, or `None` for a signal/timeout/cancel.
    pub fn exit_code(&self) -> Option<i32> {
        match self.termination {
            Termination::Exited(code) => Some(code),
            _ => None,
        }
    }

    /// Unix signal number, or `None`.
    pub fn signal(&self) -> Option<i32> {
        match self.termination {
            Termination::Signaled(signal) => Some(signal),
            _ => None,
        }
    }

    /// Stable lowercase termination name.
    pub fn termination_name(&self) -> &'static str {
        match self.termination {
            Termination::Exited(_) => "exited",
            Termination::Signaled(_) => "signaled",
            Termination::TimedOut => "timed_out",
            Termination::Canceled => "canceled",
        }
    }
}

/// Non-terminal snapshot of a running task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessSnapshot {
    /// Captured stdout so far.
    pub stdout: Vec<u8>,
    /// Captured stderr so far.
    pub stderr: Vec<u8>,
    /// Whether stdout overflowed the combined budget.
    pub stdout_truncated: bool,
    /// Whether stderr overflowed the combined budget.
    pub stderr_truncated: bool,
    /// Whether the pipes reached EOF (the child side is closed).
    pub eof: bool,
}

/// Why the supervisor could not start or finish a child.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessError {
    /// The program could not be started.
    Spawn {
        /// Program text as supplied by the caller.
        program: String,
        /// Classified spawn failure.
        kind: SpawnErrorKind,
        /// Lower-level error text.
        message: String,
    },
    /// The supervisor could not create pipes/readers or wait.
    Io {
        /// Lower-level error text.
        message: String,
    },
    /// The output budget was exceeded under [`OverflowPolicy::Fail`].
    OutputTooLarge {
        /// The combined byte budget that was exceeded.
        limit: usize,
    },
}

/// Classification of a spawn failure, for actionable host diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpawnErrorKind {
    /// The program does not exist on PATH or at the given path.
    NotFound,
    /// The program exists but is not executable / access was denied.
    PermissionDenied,
    /// Any other start failure.
    Other,
}

impl std::fmt::Display for ProcessError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProcessError::Spawn {
                program, message, ..
            } => write!(formatter, "cannot start `{program}`: {message}"),
            ProcessError::Io { message } => write!(formatter, "{message}"),
            ProcessError::OutputTooLarge { limit } => {
                write!(formatter, "output exceeded the {limit} byte limit")
            }
        }
    }
}

impl std::error::Error for ProcessError {}

/// A running child with bounded, concurrently drained output.
///
/// Dropping a live task kills its process group and reaps it, so a run cannot
/// leak children. `wait`/`poll` may be called repeatedly; the terminal result is
/// cached after the first reap.
pub struct SpawnedProcess {
    program: String,
    child: Child,
    stdout: ReaderState,
    stderr: ReaderState,
    start: Instant,
    deadline: Option<Instant>,
    limit: usize,
    policy: OverflowPolicy,
    overflow: Arc<AtomicBool>,
    /// Set when the child was reaped by us or by a cancel/timeout.
    reaped: bool,
    timed_out: bool,
    canceled: bool,
    terminal: Option<ProcessOutput>,
}

/// Result of a bounded wait.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaitOutcome {
    /// The child reached a terminal state.
    Terminal(ProcessOutput),
    /// The wait budget expired while the child is still running.
    WaitTimeout,
}

struct ReaderState {
    data: Arc<Mutex<Vec<u8>>>,
    done: Arc<AtomicBool>,
    truncated: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl SpawnedProcess {
    /// Spawn a configured command under the shared supervisor.
    ///
    /// The caller supplies the fully configured [`Command`] (program, argv,
    /// cwd and environment). The supervisor owns stdio and lifecycle.
    pub fn spawn(
        mut command: Command,
        stdin: Option<Vec<u8>>,
        timeout: Option<Duration>,
        output_limit: usize,
        policy: OverflowPolicy,
    ) -> Result<Self, ProcessError> {
        let program = command.get_program().to_string_lossy().into_owned();
        command
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // SAFETY: setpgid is async-signal-safe and only runs between fork
            // and exec; the child becomes its own process-group leader so the
            // whole group can be terminated and reaped.
            unsafe {
                command.pre_exec(|| {
                    if libc::setpgid(0, 0) == -1 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        let start = Instant::now();
        let mut child = command.spawn().map_err(|error| ProcessError::Spawn {
            program: program.clone(),
            kind: classify_spawn(&error),
            message: error.to_string(),
        })?;
        let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
            kill_and_reap(&mut child);
            return Err(ProcessError::Io {
                message: "the child stdout/stderr pipes could not be captured".to_string(),
            });
        };
        if let Some(payload) = stdin {
            let Some(mut writer) = child.stdin.take() else {
                kill_and_reap(&mut child);
                return Err(ProcessError::Io {
                    message: "the child stdin pipe could not be captured".to_string(),
                });
            };
            // Writing must never block the supervisor; the thread closes the
            // handle at the end, which signals EOF to the child.
            if let Err(error) = thread::Builder::new()
                .name("marqdo-process-stdin".to_string())
                .spawn(move || {
                    let _ = writer.write_all(&payload);
                    let _ = writer.flush();
                })
            {
                kill_and_reap(&mut child);
                return Err(ProcessError::Io {
                    message: format!("cannot start the stdin writer: {error}"),
                });
            }
        }

        let total = Arc::new(AtomicUsize::new(0));
        let overflow = Arc::new(AtomicBool::new(false));
        let stdout = match spawn_reader(
            stdout,
            Arc::clone(&total),
            Arc::clone(&overflow),
            output_limit,
            policy,
        ) {
            Ok(reader) => reader,
            Err(error) => {
                kill_and_reap(&mut child);
                return Err(error);
            }
        };
        let stderr = match spawn_reader(
            stderr,
            Arc::clone(&total),
            Arc::clone(&overflow),
            output_limit,
            policy,
        ) {
            Ok(reader) => reader,
            Err(error) => {
                kill_and_reap(&mut child);
                drop(stdout);
                return Err(error);
            }
        };

        Ok(Self {
            program,
            child,
            stdout,
            stderr,
            start,
            deadline: timeout.and_then(|timeout| start.checked_add(timeout)),
            limit: output_limit,
            policy,
            overflow,
            reaped: false,
            timed_out: false,
            canceled: false,
            terminal: None,
        })
    }

    /// The program text the caller asked to start.
    pub fn program(&self) -> &str {
        &self.program
    }

    /// Wall-clock time spent in this task so far.
    pub fn elapsed(&self) -> Duration {
        self.start.elapsed()
    }

    /// Whether the child has not reached a terminal state yet.
    pub fn is_running(&mut self) -> bool {
        self.poll().is_none()
    }

    /// Poll without blocking. Returns the terminal result once available.
    pub fn poll(&mut self) -> Option<ProcessOutput> {
        if let Some(terminal) = &self.terminal {
            return Some(terminal.clone());
        }
        if !self.reaped {
            if self.overflow.load(Ordering::Acquire) && self.policy == OverflowPolicy::Fail {
                kill_and_reap(&mut self.child);
                self.reaped = true;
                // `Fail` overflow is an error, not a terminal output; the
                // caller maps it through `finish_error`.
                return None;
            }
            match self.child.try_wait() {
                Ok(Some(_)) => {
                    self.reaped = true;
                }
                Ok(None) => {}
                Err(_) => {
                    kill_and_reap(&mut self.child);
                    self.reaped = true;
                }
            }
            if !self.reaped {
                if let Some(deadline) = self.deadline {
                    if Instant::now() >= deadline {
                        self.timed_out = true;
                        kill_and_reap(&mut self.child);
                        self.reaped = true;
                    }
                }
            }
        }
        if self.reaped {
            let output = self.collect();
            self.terminal = Some(output.clone());
            return Some(output);
        }
        None
    }

    /// Wait up to `budget` for a terminal state. `None` means wait for the
    /// child's own deadline (no additional budget).
    pub fn wait(&mut self, budget: Option<Duration>) -> Result<WaitOutcome, ProcessError> {
        let deadline = budget.and_then(|budget| Instant::now().checked_add(budget));
        loop {
            if let Some(terminal) = self.poll() {
                return Ok(WaitOutcome::Terminal(terminal));
            }
            // A `Fail` overflow is reported as a supervisor error.
            if self.overflow.load(Ordering::Acquire) && self.policy == OverflowPolicy::Fail {
                return Err(ProcessError::OutputTooLarge { limit: self.limit });
            }
            if let Some(deadline) = deadline {
                if Instant::now() >= deadline {
                    return Ok(WaitOutcome::WaitTimeout);
                }
            }
            thread::sleep(POLL_INTERVAL);
        }
    }

    /// Cancel the task: kill its process group and reap it. Returns whether the
    /// child was still running.
    pub fn cancel(&mut self) -> bool {
        if self.terminal.is_some() || self.reaped {
            return false;
        }
        // A child that already exited between the check and the kill remains a
        // normal terminal state; only set `canceled` when we actually reaped a
        // running child.
        let running = matches!(self.child.try_wait(), Ok(None));
        if running {
            self.canceled = true;
        }
        kill_and_reap(&mut self.child);
        self.reaped = true;
        running
    }

    /// Cumulative bounded snapshot of the captured output so far.
    pub fn snapshot(&mut self) -> ProcessSnapshot {
        let stdout_done = self.stdout.done.load(Ordering::Acquire);
        let stderr_done = self.stderr.done.load(Ordering::Acquire);
        ProcessSnapshot {
            stdout: self.stdout.bytes(),
            stderr: self.stderr.bytes(),
            stdout_truncated: self.stdout.truncated.load(Ordering::Acquire),
            stderr_truncated: self.stderr.truncated.load(Ordering::Acquire),
            eof: stdout_done && stderr_done,
        }
    }

    fn collect(&mut self) -> ProcessOutput {
        let stdout = collect_reader(&mut self.stdout);
        let stderr = collect_reader(&mut self.stderr);
        let duration = self.start.elapsed();
        // `try_wait` was called before reaping, so the status is still
        // available through the cached state. `Child::try_wait` caches the
        // status internally; a second call returns the same value.
        let termination = if self.canceled {
            Termination::Canceled
        } else if self.timed_out {
            Termination::TimedOut
        } else {
            match self.child.try_wait() {
                Ok(Some(status)) => termination_of(status),
                _ => Termination::Exited(-1),
            }
        };
        ProcessOutput {
            termination,
            stdout,
            stderr,
            stdout_truncated: self.stdout.truncated.load(Ordering::Acquire),
            stderr_truncated: self.stderr.truncated.load(Ordering::Acquire),
            duration,
        }
    }
}

impl ReaderState {
    fn bytes(&self) -> Vec<u8> {
        self.data
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }
}

impl Drop for SpawnedProcess {
    fn drop(&mut self) {
        if !self.reaped {
            kill_and_reap(&mut self.child);
            self.reaped = true;
        }
    }
}

/// One-shot blocking convenience wrapper.
pub fn run_command(
    command: Command,
    stdin: Option<Vec<u8>>,
    timeout: Duration,
    output_limit: usize,
    policy: OverflowPolicy,
) -> Result<ProcessOutput, ProcessError> {
    let mut process = SpawnedProcess::spawn(command, stdin, Some(timeout), output_limit, policy)?;
    match process.wait(None)? {
        WaitOutcome::Terminal(output) => Ok(output),
        WaitOutcome::WaitTimeout => Err(ProcessError::Io {
            message: "the supervisor reported a wait timeout without a wait budget".to_string(),
        }),
    }
}

fn termination_of(status: ExitStatus) -> Termination {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return Termination::Signaled(signal);
        }
    }
    Termination::Exited(status.code().unwrap_or(-1))
}

fn classify_spawn(error: &io::Error) -> SpawnErrorKind {
    match error.kind() {
        io::ErrorKind::NotFound => SpawnErrorKind::NotFound,
        io::ErrorKind::PermissionDenied => SpawnErrorKind::PermissionDenied,
        _ => SpawnErrorKind::Other,
    }
}

fn spawn_reader<R: Read + Send + 'static>(
    mut stream: R,
    total: Arc<AtomicUsize>,
    overflow: Arc<AtomicBool>,
    limit: usize,
    policy: OverflowPolicy,
) -> Result<ReaderState, ProcessError> {
    let data = Arc::new(Mutex::new(Vec::new()));
    let done = Arc::new(AtomicBool::new(false));
    let truncated = Arc::new(AtomicBool::new(false));
    let thread_data = Arc::clone(&data);
    let thread_done = Arc::clone(&done);
    let thread_truncated = Arc::clone(&truncated);
    let handle = thread::Builder::new()
        .name("marqdo-process-output".to_string())
        .spawn(move || {
            let mut buffer = [0_u8; 8192];
            loop {
                match stream.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(read) => {
                        let previous = total.fetch_add(read, Ordering::AcqRel);
                        let allowed = limit.saturating_sub(previous).min(read);
                        if allowed > 0 {
                            if let Ok(mut guard) = thread_data.lock() {
                                guard.extend_from_slice(&buffer[..allowed]);
                            }
                        }
                        if allowed < read {
                            thread_truncated.store(true, Ordering::Release);
                            overflow.store(true, Ordering::Release);
                            if policy == OverflowPolicy::Fail {
                                // The supervisor kills the child; stop reading.
                                break;
                            }
                            // Truncate: keep draining so the child never blocks
                            // on a full pipe; extra bytes are discarded.
                        }
                    }
                    Err(ref error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            thread_done.store(true, Ordering::Release);
        })
        .map_err(|error| ProcessError::Io {
            message: format!("cannot start the output reader: {error}"),
        })?;
    Ok(ReaderState {
        data,
        done,
        truncated,
        handle: Some(handle),
    })
}

fn collect_reader(state: &mut ReaderState) -> Vec<u8> {
    let deadline = Instant::now().checked_add(READER_GRACE);
    while !state.done.load(Ordering::Acquire) {
        match deadline {
            Some(deadline) if Instant::now() >= deadline => break,
            _ => thread::sleep(Duration::from_millis(1)),
        }
    }
    let bytes = state.bytes();
    if state.done.load(Ordering::Acquire) {
        if let Some(handle) = state.handle.take() {
            let _ = handle.join();
        }
    }
    bytes
}

fn kill_and_reap(child: &mut Child) {
    #[cfg(unix)]
    {
        // The child is its own process-group leader (setpgid in pre_exec), so
        // the negative pid terminates surviving grandchildren too.
        let pid = child.id() as i32;
        if pid > 0 {
            // SAFETY: kill(2) with a negative pid targets that process group;
            // failure is harmless (the child may already be gone).
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
        }
    }
    #[cfg(windows)]
    {
        // Best effort for descendants; the direct child is killed below. This
        // is not an OS sandbox and a detached process may survive.
        let pid = child.id().to_string();
        if let Ok(system_root) = std::env::var("SYSTEMROOT") {
            let taskkill = Path::new(&system_root)
                .join("System32")
                .join("taskkill.exe");
            let _ = Command::new(taskkill)
                .args(["/T", "/F", "/PID", &pid])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Build the child command environment: cleared, then just the exact entries
/// the caller authorized. This is hygiene, not a capability.
pub fn command_with_environment(
    program: impl AsRef<OsStr>,
    environment: &[(OsString, OsString)],
) -> Command {
    let mut command = Command::new(program);
    command.env_clear();
    for (name, value) in environment {
        command.env(name, value);
    }
    #[cfg(windows)]
    {
        for name in ["SYSTEMROOT", "WINDIR"] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn shell_program() -> &'static str {
        if cfg!(windows) {
            "cmd"
        } else {
            "sh"
        }
    }

    #[test]
    fn truncate_keeps_reading_and_flags_the_overflow() {
        let mut command = Command::new(shell_program());
        if cfg!(windows) {
            command.args(["/C", "echo 0123456789"]);
        } else {
            command.args(["-c", "printf '0123456789'"]);
        }
        let output = run_command(
            command,
            None,
            Duration::from_secs(5),
            4,
            OverflowPolicy::Truncate,
        )
        .expect("run");
        assert_eq!(output.termination, Termination::Exited(0));
        assert!(output.stdout_truncated);
        assert_eq!(output.stdout, b"0123");
    }

    #[test]
    fn large_both_streams_do_not_deadlock() {
        let mut command = Command::new(shell_program());
        if cfg!(windows) {
            command.args(["/C", "for /L %i in (1,1,20000) do @echo out"]);
        } else {
            command.args([
                "-c",
                "i=0; while [ $i -lt 20000 ]; do printf 'out %s\\n' \"$i\"; printf 'err %s\\n' \"$i\" >&2; i=$((i+1)); done",
            ]);
        }
        let output = run_command(
            command,
            None,
            Duration::from_secs(30),
            64 * 1024,
            OverflowPolicy::Truncate,
        )
        .expect("run");
        assert!(matches!(output.termination, Termination::Exited(0)));
        // One combined budget is shared by both streams; no reader deadlock.
        assert_eq!(output.stdout.len() + output.stderr.len(), 64 * 1024);
        assert!(output.stdout_truncated || output.stderr_truncated);
    }

    #[test]
    fn timeout_is_a_real_terminal_state() {
        let mut command = Command::new(shell_program());
        if cfg!(windows) {
            command.args(["/C", "ping -n 6 127.0.0.1 >NUL"]);
        } else {
            command.args(["-c", "sleep 5"]);
        }
        let started = Instant::now();
        let output = run_command(
            command,
            None,
            Duration::from_millis(300),
            1024,
            OverflowPolicy::Truncate,
        )
        .expect("run");
        assert_eq!(output.termination, Termination::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(4));
    }

    #[test]
    fn task_cancel_and_snapshot_work() {
        let mut command = Command::new(shell_program());
        if cfg!(windows) {
            command.args(["/C", "echo ready & ping -n 6 127.0.0.1 >NUL"]);
        } else {
            command.args(["-c", "printf ready; sleep 5"]);
        }
        let mut process = SpawnedProcess::spawn(
            command,
            None,
            Some(Duration::from_secs(30)),
            4096,
            OverflowPolicy::Truncate,
        )
        .expect("spawn");
        thread::sleep(Duration::from_millis(100));
        let snapshot = process.snapshot();
        assert!(String::from_utf8_lossy(&snapshot.stdout).contains("ready"));
        assert!(process.is_running());
        assert!(process.cancel());
        let output = process.poll().expect("terminal");
        assert_eq!(output.termination, Termination::Canceled);
    }
}
