//! Explicitly granted bounded process execution (ADR-0044/ADR-0078).
//!
//! The child is **not** an OS sandbox: it inherits the CLI user's privileges.
//! The host checks an exact program grant before this module is called. The
//! actual supervision (concurrent bounded pipe draining, stdin writer thread,
//! monotonic deadline, process-group kill) lives in the one shared
//! `marqdo_foreign::supervisor` used by foreign kernels too.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use marqdo_foreign::supervisor::{
    OverflowPolicy, ProcessError, SpawnErrorKind, SpawnedProcess, Termination, WaitOutcome,
};
use marqdo_value::{ErrorCategory, RuntimeError, Value};

use crate::capability::Capabilities;

/// Default wall-clock budget for `process.run` (milliseconds).
pub(crate) const DEFAULT_TIMEOUT_MS: u64 = 5_000;
/// Host cap for a caller-provided process timeout (milliseconds).
pub(crate) const MAX_TIMEOUT_MS: u64 = 600_000;
/// Default combined stdout+stderr budget.
pub(crate) const DEFAULT_OUTPUT_LIMIT: usize = 1024 * 1024;
/// Host cap for a caller-provided combined output budget.
pub(crate) const MAX_OUTPUT_LIMIT: usize = 16 * 1024 * 1024;
/// Maximum explicitly provided stdin bytes.
pub(crate) const MAX_STDIN_BYTES: usize = 1024 * 1024;
/// Maximum explicitly granted environment names per call.
pub(crate) const MAX_ENV_NAMES: usize = 32;
/// Maximum open process-task handles in one run.
pub(crate) const MAX_LIVE_TASKS: usize = 8;

/// Validated options for one `process.*` invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProcessOptions {
    /// Wall-clock budget.
    pub timeout: Duration,
    /// Combined stdout+stderr byte budget.
    pub output_limit: usize,
    /// Existing project-relative working directory.
    pub cwd: PathBuf,
    /// Explicit stdin bytes; `None` closes stdin.
    pub stdin: Option<Vec<u8>>,
    /// Exact environment names to copy from the host (each already granted).
    pub env_names: Vec<String>,
}

impl ProcessOptions {
    /// Build defaults rooted at the project root.
    pub fn defaults(root: &Path) -> Self {
        Self {
            timeout: Duration::from_millis(DEFAULT_TIMEOUT_MS),
            output_limit: DEFAULT_OUTPUT_LIMIT,
            cwd: root.to_path_buf(),
            stdin: None,
            env_names: Vec::new(),
        }
    }

    /// Parse the optional third `process.run`/`process.spawn` argument.
    ///
    /// Shape, type, range and cwd errors are recoverable `{ok:false,...}`
    /// values returned as `Err`; capability checks happen in the dispatcher.
    pub fn parse(value: Option<&Value>, root: &Path) -> Result<Self, Value> {
        let mut options = Self::defaults(root);
        let Some(value) = value else {
            return Ok(options);
        };
        // An optional `.mq.md` parameter commonly defaults to `None`; it means
        // "use every default", never an implicit empty option map.
        if matches!(value, Value::None) {
            return Ok(options);
        }
        let Value::Map(entries) = value else {
            return Err(process_error(
                "process.invalid_option",
                format!(
                    "process options must be a Map, got {}; accepted keys: timeout_ms, output_limit, cwd, stdin, env_names",
                    value.type_name()
                ),
            ));
        };
        for (key, value) in entries {
            match key.as_str() {
                "timeout_ms" => {
                    let Value::Int(value) = value else {
                        return Err(invalid_key_type(key, "Int", value, root));
                    };
                    let Some(ms) = bigint_to_u64(value) else {
                        return Err(invalid_key_range(key, "1..=600000", root));
                    };
                    if ms == 0 || ms > MAX_TIMEOUT_MS {
                        return Err(invalid_key_range(key, "1..=600000", root));
                    }
                    options.timeout = Duration::from_millis(ms);
                }
                "output_limit" => {
                    let Value::Int(value) = value else {
                        return Err(invalid_key_type(key, "Int", value, root));
                    };
                    let Some(limit) = bigint_to_usize(value) else {
                        return Err(invalid_key_range(key, "1024..=16777216", root));
                    };
                    if !(1024..=MAX_OUTPUT_LIMIT).contains(&limit) {
                        return Err(invalid_key_range(key, "1024..=16777216", root));
                    }
                    options.output_limit = limit;
                }
                "cwd" => {
                    let Value::Text(text) = value else {
                        return Err(invalid_key_type(key, "Text", value, root));
                    };
                    options.cwd = match resolve_cwd(root, text) {
                        Ok(path) => path,
                        Err(message) => {
                            return Err(process_error("process.invalid_cwd", message));
                        }
                    };
                }
                "stdin" => {
                    let Value::Text(text) = value else {
                        return Err(invalid_key_type(key, "Text", value, root));
                    };
                    if text.len() > MAX_STDIN_BYTES {
                        return Err(process_error(
                            "process.stdin_too_large",
                            format!(
                                "stdin is {} bytes, exceeding the {MAX_STDIN_BYTES} byte limit",
                                text.len()
                            ),
                        ));
                    }
                    options.stdin = Some(text.as_bytes().to_vec());
                }
                "env_names" => {
                    let Value::List(values) = value else {
                        return Err(invalid_key_type(key, "List<Text>", value, root));
                    };
                    if values.len() > MAX_ENV_NAMES {
                        return Err(process_error(
                            "process.invalid_option",
                            format!(
                                "env_names has {} entries, exceeding the {MAX_ENV_NAMES} name limit",
                                values.len()
                            ),
                        ));
                    }
                    let mut names = Vec::with_capacity(values.len());
                    for value in values {
                        let Value::Text(name) = value else {
                            return Err(process_error(
                                "process.invalid_option",
                                format!(
                                    "env_names entries must be Text, got {}; accepted keys: timeout_ms, output_limit, cwd, stdin, env_names",
                                    value.type_name()
                                ),
                            ));
                        };
                        if name.is_empty()
                            || name.contains('=')
                            || name.contains('\0')
                            || name.chars().any(|c| c == '\n' || c == '\r')
                        {
                            return Err(process_error(
                                "process.invalid_option",
                                format!("`{name}` is not a valid environment variable name"),
                            ));
                        }
                        names.push(name.clone());
                    }
                    options.env_names = names;
                }
                other => {
                    return Err(process_error(
                        "process.invalid_option",
                        format!(
                            "unknown process option `{other}`; accepted keys: timeout_ms, output_limit, cwd, stdin, env_names"
                        ),
                    ));
                }
            }
        }
        Ok(options)
    }

    /// Copy granted host environment names into explicit child entries.
    ///
    /// `process.env_missing` is recoverable: the caller can grant and export
    /// the variable, or omit the name. Values are never included in the
    /// diagnostic or result.
    pub fn environment(&self) -> Result<Vec<(OsString, OsString)>, Value> {
        let mut environment = Vec::with_capacity(self.env_names.len());
        for name in &self.env_names {
            let Some(value) = std::env::var_os(name) else {
                return Err(process_error(
                    "process.env_missing",
                    format!(
                        "granted environment variable `{name}` is not set in the host process; export it in the deployment environment or remove it from env_names"
                    ),
                ));
            };
            environment.push((OsString::from(name), value));
        }
        Ok(environment)
    }
}

/// Convert a non-negative BigInt to `u64` without adding a dependency.
fn bigint_to_u64(value: &impl std::fmt::Display) -> Option<u64> {
    let text = value.to_string();
    if text.starts_with('-') {
        return None;
    }
    text.parse().ok()
}

/// Convert a non-negative BigInt to `usize` without adding a dependency.
fn bigint_to_usize(value: &impl std::fmt::Display) -> Option<usize> {
    let raw = bigint_to_u64(value)?;
    usize::try_from(raw).ok()
}

fn invalid_key_type(key: &str, expected: &str, actual: &Value, root: &Path) -> Value {
    let _ = root;
    process_error(
        "process.invalid_option",
        format!(
            "process option `{key}` must be {expected}, got {}; accepted keys: timeout_ms, output_limit, cwd, stdin, env_names",
            actual.type_name()
        ),
    )
}

fn invalid_key_range(key: &str, range: &str, root: &Path) -> Value {
    let _ = root;
    process_error(
        "process.invalid_option",
        format!("process option `{key}` must be an Int in {range}"),
    )
}

fn resolve_cwd(root: &Path, text: &str) -> Result<PathBuf, String> {
    if text.trim().is_empty() {
        return Err("process option `cwd` must not be empty".to_string());
    }
    let relative = Path::new(text);
    if relative.is_absolute()
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_) | Component::CurDir))
    {
        return Err(format!(
            "process option `cwd` must be a project-relative path without `..`, got `{text}`"
        ));
    }
    let candidate = root.join(relative);
    let canonical = candidate.canonicalize().map_err(|error| {
        format!("process option `cwd` `{text}` does not resolve to an existing directory: {error}")
    })?;
    let canonical_root = root
        .canonicalize()
        .map_err(|error| format!("the project root could not be resolved: {error}"))?;
    if !canonical.starts_with(&canonical_root) {
        return Err(format!(
            "process option `cwd` `{text}` escapes the project root"
        ));
    }
    if !canonical.is_dir() {
        return Err(format!("process option `cwd` `{text}` is not a directory"));
    }
    Ok(canonical)
}

/// Recoverable process result: `{ok:false, code, message}`.
pub(crate) fn process_error(code: &str, message: impl Into<String>) -> Value {
    let mut map = BTreeMap::new();
    map.insert("ok".to_string(), Value::Bool(false));
    map.insert("code".to_string(), Value::text(code));
    map.insert("message".to_string(), Value::text(message.into()));
    Value::Map(map)
}

/// Build the child command: cleared environment, exactly `PATH` plus the
/// explicitly granted names, and the validated cwd. Windows keeps only the
/// system-root variables required for process creation.
fn process_command(
    program: &str,
    args: &[String],
    options: &ProcessOptions,
    environment: &[(OsString, OsString)],
) -> Command {
    let mut command = Command::new(program);
    command.args(args).current_dir(&options.cwd).env_clear();
    if let Some(path) = std::env::var_os("PATH") {
        command.env("PATH", path);
    }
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

/// A parse/capability failure: either a recoverable `{ok:false}` value or a
/// fatal structured runtime error.
pub(crate) enum ProcessFailure {
    /// Recoverable expected condition.
    Recoverable(Value),
    /// Fatal capability/type error.
    Fatal(RuntimeError),
}

/// Parsed, capability-checked invocation shared by every `process.*` spawn.
pub(crate) struct Prepared {
    /// Program text as supplied.
    pub program: String,
    /// Exact argv.
    pub args: Vec<String>,
    /// Validated options.
    pub options: ProcessOptions,
    /// Explicit child environment entries.
    pub environment: Vec<(OsString, OsString)>,
}

/// Parse `[program, args[, options]]`, validate option shape, cwd and the
/// exact grants, without starting a process.
pub(crate) fn prepare(
    root: &Path,
    arguments: &[Value],
    capabilities: &Capabilities,
    span: Option<marqdo_span::Span>,
) -> Result<Prepared, ProcessFailure> {
    if arguments.len() != 2 && arguments.len() != 3 {
        return Err(ProcessFailure::Fatal(RuntimeError::new(
            ErrorCategory::Arity,
            span,
            format!(
                "process operation expects 2 or 3 arguments (program, args[, options]), got {}",
                arguments.len()
            ),
        )));
    }
    let program_type = arguments[0].type_name();
    let Value::Text(program) = &arguments[0] else {
        return Err(ProcessFailure::Fatal(RuntimeError::type_error(
            span,
            format!("process operation expects a Text program, got {program_type}"),
        )));
    };
    let args_type = arguments[1].type_name();
    let Value::List(values) = &arguments[1] else {
        return Err(ProcessFailure::Fatal(RuntimeError::type_error(
            span,
            format!("process operation expects a List of Text arguments, got {args_type}"),
        )));
    };
    let mut args = Vec::with_capacity(values.len());
    for value in values {
        let value_type = value.type_name();
        let Value::Text(value) = value else {
            return Err(ProcessFailure::Fatal(RuntimeError::type_error(
                span,
                format!("process arguments must be Text, got {value_type}"),
            )));
        };
        args.push(value.clone());
    }
    capabilities
        .check_process(program, span)
        .map_err(ProcessFailure::Fatal)?;
    let options =
        ProcessOptions::parse(arguments.get(2), root).map_err(ProcessFailure::Recoverable)?;
    for name in &options.env_names {
        capabilities
            .check_env(name, span)
            .map_err(ProcessFailure::Fatal)?;
    }
    let environment = options.environment().map_err(ProcessFailure::Recoverable)?;
    Ok(Prepared {
        program: program.clone(),
        args,
        options,
        environment,
    })
}

/// Start a prepared task through the shared supervisor.
pub(crate) fn spawn_task(prepared: &Prepared) -> Result<SpawnedProcess, Value> {
    let command = process_command(
        &prepared.program,
        &prepared.args,
        &prepared.options,
        &prepared.environment,
    );
    SpawnedProcess::spawn(
        command,
        prepared.options.stdin.clone(),
        Some(prepared.options.timeout),
        prepared.options.output_limit,
        OverflowPolicy::Truncate,
    )
    .map_err(|error| supervisor_error(&prepared.program, error))
}

/// Running/terminal task status without blocking.
pub(crate) fn task_status_value(task: &mut SpawnedProcess) -> Value {
    let terminal = task.poll();
    let snapshot = task.snapshot();
    let mut value = BTreeMap::new();
    match &terminal {
        Some(output) => {
            value.insert("state".to_string(), Value::text(output.termination_name()));
            value.insert(
                "exit_code".to_string(),
                match output.exit_code() {
                    Some(code) => Value::int(code as i64),
                    None => Value::None,
                },
            );
            value.insert(
                "signal".to_string(),
                match output.signal() {
                    Some(signal) => Value::int(signal as i64),
                    None => Value::None,
                },
            );
            value.insert(
                "timed_out".to_string(),
                Value::Bool(matches!(output.termination, Termination::TimedOut)),
            );
            value.insert(
                "duration_ms".to_string(),
                Value::int(output.duration.as_millis() as i64),
            );
        }
        None => {
            value.insert("state".to_string(), Value::text("running"));
            value.insert("exit_code".to_string(), Value::None);
            value.insert("signal".to_string(), Value::None);
            value.insert("timed_out".to_string(), Value::Bool(false));
            value.insert(
                "duration_ms".to_string(),
                Value::int(task.elapsed().as_millis() as i64),
            );
        }
    }
    value.insert(
        "stdout_bytes".to_string(),
        Value::int(snapshot.stdout.len() as i64),
    );
    value.insert(
        "stderr_bytes".to_string(),
        Value::int(snapshot.stderr.len() as i64),
    );
    value.insert(
        "stdout_truncated".to_string(),
        Value::Bool(snapshot.stdout_truncated),
    );
    value.insert(
        "stderr_truncated".to_string(),
        Value::Bool(snapshot.stderr_truncated),
    );
    value.insert("eof".to_string(), Value::Bool(snapshot.eof));
    let mut map = BTreeMap::new();
    map.insert("ok".to_string(), Value::Bool(true));
    map.insert("value".to_string(), Value::Map(value));
    Value::Map(map)
}

/// Cumulative bounded output snapshot; lossy only where an in-flight snapshot
/// may end mid-codepoint, and the loss is reported explicitly.
pub(crate) fn task_output_value(task: &mut SpawnedProcess) -> Value {
    let snapshot = task.snapshot();
    let stdout = String::from_utf8_lossy(&snapshot.stdout);
    let stderr = String::from_utf8_lossy(&snapshot.stderr);
    let stdout_lossy = matches!(stdout, std::borrow::Cow::Owned(_));
    let stderr_lossy = matches!(stderr, std::borrow::Cow::Owned(_));
    let mut value = BTreeMap::new();
    value.insert("stdout".to_string(), Value::text(stdout.into_owned()));
    value.insert("stderr".to_string(), Value::text(stderr.into_owned()));
    value.insert("stdout_lossy".to_string(), Value::Bool(stdout_lossy));
    value.insert("stderr_lossy".to_string(), Value::Bool(stderr_lossy));
    value.insert(
        "stdout_truncated".to_string(),
        Value::Bool(snapshot.stdout_truncated),
    );
    value.insert(
        "stderr_truncated".to_string(),
        Value::Bool(snapshot.stderr_truncated),
    );
    value.insert("eof".to_string(), Value::Bool(snapshot.eof));
    let mut map = BTreeMap::new();
    map.insert("ok".to_string(), Value::Bool(true));
    map.insert("value".to_string(), Value::Map(value));
    Value::Map(map)
}

/// Wait budget for `process.wait` (only `timeout_ms` is accepted).
pub(crate) fn parse_wait_budget(value: Option<&Value>, root: &Path) -> Result<Duration, Value> {
    let Some(value) = value else {
        return Ok(Duration::from_millis(DEFAULT_TIMEOUT_MS));
    };
    if matches!(value, Value::None) {
        return Ok(Duration::from_millis(DEFAULT_TIMEOUT_MS));
    }
    let Value::Map(entries) = value else {
        return Err(process_error(
            "process.invalid_option",
            format!(
                "process.wait options must be a Map with only timeout_ms, got {}",
                value.type_name()
            ),
        ));
    };
    let _ = root;
    for key in entries.keys() {
        if key != "timeout_ms" {
            return Err(process_error(
                "process.invalid_option",
                format!("unknown process.wait option `{key}`; accepted keys: timeout_ms"),
            ));
        }
    }
    let Some(timeout) = entries.get("timeout_ms") else {
        return Ok(Duration::from_millis(DEFAULT_TIMEOUT_MS));
    };
    let Value::Int(timeout) = timeout else {
        return Err(process_error(
            "process.invalid_option",
            format!(
                "process.wait option `timeout_ms` must be Int, got {}",
                timeout.type_name()
            ),
        ));
    };
    let Some(ms) = bigint_to_u64(timeout) else {
        return Err(invalid_key_range(
            "timeout_ms",
            "1..=600000",
            Path::new("."),
        ));
    };
    if ms == 0 || ms > MAX_TIMEOUT_MS {
        return Err(invalid_key_range(
            "timeout_ms",
            "1..=600000",
            Path::new("."),
        ));
    }
    Ok(Duration::from_millis(ms))
}

/// Bounded wait for a task; a wait budget expiry leaves the task running.
pub(crate) fn wait_task_value(task: &mut SpawnedProcess, budget: Duration) -> Value {
    match task.wait(Some(budget)) {
        Ok(WaitOutcome::Terminal(output)) => terminal_value(task.program(), &output),
        Ok(WaitOutcome::WaitTimeout) => process_error(
            "process.wait_timeout",
            format!(
                "the task is still running after the {} ms wait budget; inspect process.status/process.output, wait again, or cancel it with process.cancel",
                budget.as_millis()
            ),
        ),
        Err(error) => supervisor_error(task.program(), error),
    }
}

/// Cancel a task and report whether it was still running.
pub(crate) fn cancel_task_value(task: &mut SpawnedProcess) -> Value {
    let canceled = task.cancel();
    let _ = task.poll();
    let mut value = BTreeMap::new();
    value.insert("canceled".to_string(), Value::Bool(canceled));
    let mut map = BTreeMap::new();
    map.insert("ok".to_string(), Value::Bool(true));
    map.insert("value".to_string(), Value::Map(value));
    Value::Map(map)
}

pub(crate) fn supervisor_error(program: &str, error: ProcessError) -> Value {
    match error {
        ProcessError::Spawn { kind, message, .. } => match kind {
            SpawnErrorKind::NotFound => process_error(
                "process.not_found",
                format!(
                    "program `{program}` was not found on PATH or at the given path; install it and grant it with --allow-process {program}"
                ),
            ),
            SpawnErrorKind::PermissionDenied => process_error(
                "process.permission_denied",
                format!(
                    "cannot execute `{program}`: {message}; check its file mode and shebang, then grant it with --allow-process {program}"
                ),
            ),
            SpawnErrorKind::Other => process_error(
                "process.spawn_failed",
                format!("cannot start `{program}`: {message}"),
            ),
        },
        ProcessError::Io { message } => process_error("process.spawn_failed", message),
        ProcessError::OutputTooLarge { limit } => process_error(
            "process.invalid_option",
            format!("internal output policy overflow at {limit} bytes"),
        ),
    }
}

/// Render one terminal process result as the public `{ok,value}` map.
pub(crate) fn terminal_value(
    program: &str,
    output: &marqdo_foreign::supervisor::ProcessOutput,
) -> Value {
    let stdout = match decode_stream(&output.stdout, output.stdout_truncated) {
        Some(text) => text,
        None => {
            return process_error(
                "process.output_not_unicode",
                format!(
                    "process `{program}` produced non-UTF-8 stdout; redirect the tool's own output to a project file and read it with fs.read_at, or request text output"
                ),
            )
        }
    };
    let stderr = match decode_stream(&output.stderr, output.stderr_truncated) {
        Some(text) => text,
        None => {
            return process_error(
                "process.output_not_unicode",
                format!(
                    "process `{program}` produced non-UTF-8 stderr; redirect the tool's own output to a project file and read it with fs.read_at, or request text output"
                ),
            )
        }
    };
    let mut value = BTreeMap::new();
    value.insert(
        "exit_code".to_string(),
        match output.exit_code() {
            Some(code) => Value::int(code as i64),
            None => Value::None,
        },
    );
    value.insert(
        "signal".to_string(),
        match output.signal() {
            Some(signal) => Value::int(signal as i64),
            None => Value::None,
        },
    );
    value.insert(
        "termination".to_string(),
        Value::text(output.termination_name()),
    );
    value.insert(
        "timed_out".to_string(),
        Value::Bool(matches!(output.termination, Termination::TimedOut)),
    );
    value.insert(
        "duration_ms".to_string(),
        Value::int(output.duration.as_millis() as i64),
    );
    value.insert("stdout".to_string(), Value::text(stdout));
    value.insert("stderr".to_string(), Value::text(stderr));
    value.insert(
        "stdout_truncated".to_string(),
        Value::Bool(output.stdout_truncated),
    );
    value.insert(
        "stderr_truncated".to_string(),
        Value::Bool(output.stderr_truncated),
    );
    let mut map = BTreeMap::new();
    map.insert("ok".to_string(), Value::Bool(true));
    map.insert("value".to_string(), Value::Map(value));
    Value::Map(map)
}

/// Strict UTF-8 decode; a truncated stream may end with an incomplete
/// codepoint, which is dropped instead of being replaced silently.
fn decode_stream(bytes: &[u8], truncated: bool) -> Option<String> {
    match std::str::from_utf8(bytes) {
        Ok(text) => Some(text.to_string()),
        Err(error) if truncated && error.error_len().is_none() => {
            let valid = &bytes[..error.valid_up_to()];
            std::str::from_utf8(valid).ok().map(str::to_string)
        }
        Err(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        std::env::temp_dir()
    }

    #[test]
    fn default_options_are_bounded() {
        let options = ProcessOptions::defaults(&root());
        assert_eq!(options.timeout, Duration::from_millis(DEFAULT_TIMEOUT_MS));
        assert_eq!(options.output_limit, DEFAULT_OUTPUT_LIMIT);
        assert!(options.stdin.is_none());
        assert!(options.env_names.is_empty());
    }

    #[test]
    fn unknown_option_is_recoverable() {
        let mut map = BTreeMap::new();
        map.insert("nope".to_string(), Value::int(1));
        let error = ProcessOptions::parse(Some(&Value::Map(map)), &root()).expect_err("invalid");
        assert!(matches!(error, Value::Map(_)));
    }

    #[test]
    fn truncated_incomplete_utf8_is_dropped_not_replaced() {
        // "é" is two bytes 0xC3 0xA9; truncating after the first byte must not
        // produce U+FFFD and must not fail the whole stream.
        let decoded = decode_stream(&[b'a', 0xC3], true).expect("decode");
        assert_eq!(decoded, "a");
        assert!(decode_stream(&[b'a', 0xC3], false).is_none());
        assert!(decode_stream(&[0xFF], true).is_none());
    }
}
