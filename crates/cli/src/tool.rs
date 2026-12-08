//! Generic external CLI tool protocol (spec/cli-tool.md).
//!
//! The core never knows a tool's name. It validates a user-supplied
//! `tool.json`, verifies protocol compatibility, copies the whole bundle into a
//! controlled user directory and dispatches unknown top-level commands to the
//! registered executable. This is deliberately separate from C ABI plugins and
//! foreign kernels.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::process::Command as ProcessCommand;

use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const SCHEMA: &str = "marqdo.cli-tool";
/// Version of the private installed record layout.
///
/// This is local storage, not a public protocol version: it is never reported,
/// negotiated or consumed by a Tool. It changes only when `record.json` itself
/// changes and the old record must be reinstalled.
const RECORD_VERSION: u32 = 4;
const MAX_BUNDLE_FILES: usize = 4096;
const MAX_BUNDLE_BYTES: u64 = 256 * 1024 * 1024;

const BUILTIN_COMMANDS: &[&str] = &[
    "init", "run", "call", "check", "inspect", "fmt", "plugin", "add", "remove", "lock", "sync",
    "tool", "help",
];

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct ToolManifest {
    schema: String,
    name: String,
    version: String,
    command: String,
    entrypoint: PathBuf,
    requires: Requirements,
}

/// One Tool requirement for one public protocol.
///
/// The protocol identity names the one current contract. `features` names only
/// the independently consumable capabilities the tool actually uses; an empty
/// list requires the protocol core alone. A missing required feature rejects
/// installation before any command runs. There is no revision or generation to
/// match (ADR-0077).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProtocolRequirement {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    features: Vec<String>,
}

/// Tool protocol requirements (`requires` in `tool.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Requirements {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    protocols: BTreeMap<String, ProtocolRequirement>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct BundleEntry {
    path: String,
    size: u64,
    sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ToolRecord {
    record_version: u32,
    command: String,
    name: String,
    version: String,
    entrypoint: PathBuf,
    bundle: Vec<BundleEntry>,
    bundle_sha256: String,
    source: String,
    requires: Requirements,
}

/// `marqdo tool install <manifest-or-directory>`.
pub fn install(manifest_path: &Path, json: bool) -> i32 {
    match install_inner(manifest_path) {
        Ok(record) => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "command": "tool.install",
                        "success": true,
                        "tool": record.command,
                        "version": record.version,
                        "bundle_files": record.bundle.len(),
                    })
                );
            } else {
                println!(
                    "installed tool `{}` version {} ({})",
                    record.command, record.version, record.name
                );
            }
            0
        }
        Err(error) => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({"command":"tool.install","success":false,"error":error})
                );
            } else {
                eprintln!("error: {error}");
            }
            1
        }
    }
}

fn install_inner(manifest_path: &Path) -> Result<ToolRecord, String> {
    let manifest_file = if manifest_path.is_dir() {
        manifest_path.join("tool.json")
    } else {
        manifest_path.to_path_buf()
    };
    let package_dir = manifest_file
        .parent()
        .ok_or_else(|| "manifest has no parent directory".to_string())?
        .canonicalize()
        .map_err(|error| format!("cannot open `{}`: {error}", manifest_file.display()))?;
    let manifest = ToolManifest::from_path(&manifest_file)?;
    validate_manifest(&manifest)?;
    if package_dir.join("record.json").exists() {
        return Err("tool package must not contain a root record.json".to_string());
    }
    let entrypoint_path = safe_entrypoint(&package_dir, &manifest.entrypoint)?;
    let entrypoint = relative_string(&package_dir, &entrypoint_path)?;
    let bundle = collect_bundle(&package_dir, false)?;
    if !bundle.iter().any(|entry| entry.path == entrypoint) {
        return Err("tool entrypoint is not part of the verified bundle".to_string());
    }
    let bundle_sha256 = bundle_digest(&bundle);

    let home = tool_home()?;
    std::fs::create_dir_all(&home)
        .map_err(|error| format!("cannot create tool home `{}`: {error}", home.display()))?;
    let target = home.join(&manifest.command);
    if target.exists() {
        return Err(format!(
            "tool command `{}` is already installed; remove it first",
            manifest.command
        ));
    }
    let staging = home.join(format!(
        ".staging-{}-{}",
        std::process::id(),
        unique_suffix()
    ));
    if staging.exists() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    std::fs::create_dir_all(&staging)
        .map_err(|error| format!("cannot create staging directory: {error}"))?;
    let result = (|| -> Result<(), String> {
        copy_bundle(&package_dir, &staging, &bundle)?;
        let copied = collect_bundle(&staging, false)?;
        if copied != bundle || bundle_digest(&copied) != bundle_sha256 {
            return Err("copied tool bundle does not match the source bundle".to_string());
        }
        let record = ToolRecord {
            record_version: RECORD_VERSION,
            command: manifest.command.clone(),
            name: manifest.name.clone(),
            version: manifest.version.clone(),
            entrypoint: PathBuf::from(&entrypoint),
            bundle: bundle.clone(),
            bundle_sha256: bundle_sha256.clone(),
            source: manifest_file.display().to_string(),
            requires: manifest.requires.clone(),
        };
        let record_json = serde_json::to_string_pretty(&record)
            .map_err(|error| format!("cannot serialize record: {error}"))?;
        std::fs::write(staging.join("record.json"), record_json)
            .map_err(|error| format!("cannot write record: {error}"))?;
        std::fs::rename(&staging, &target)
            .map_err(|error| format!("cannot publish tool installation: {error}"))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result.and_then(|()| load_record(&target))
}

impl ToolManifest {
    fn from_path(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|error| format!("cannot read `{}`: {error}", path.display()))?;
        let value: serde_json::Value =
            serde_json::from_str(&text).map_err(|error| format!("invalid tool.json: {error}"))?;
        retire_version_members(&value)?;
        let manifest: Self = serde_json::from_value(value).map_err(|error| {
            format!("invalid tool.json: {error}. Declare only the current protocol identities and required capability features")
        })?;
        Ok(manifest)
    }
}

/// Reject the retired versioned manifest shape with an actionable message.
///
/// The current Tool contract has no version member. A manifest that still
/// carries `schema_version`, `requires.api_revision` or a per-protocol
/// `generation` is the retired contract; it is rejected instead of being
/// silently dual-read (ADR-0077).
fn retire_version_members(value: &serde_json::Value) -> Result<(), String> {
    if value.get("schema_version").is_some() {
        return Err("tool.manifest_retired_version: tool.json carries `schema_version`, which the current contract does not define; remove it, keep `schema: \"marqdo.cli-tool\"` and declare the capabilities you need under `requires.protocols`".to_string());
    }
    let Some(requires) = value.get("requires").and_then(serde_json::Value::as_object) else {
        return Ok(());
    };
    if requires.contains_key("api_revision") {
        return Err("tool.manifest_retired_version: tool.json carries `requires.api_revision`, which the current contract does not define; remove it and declare any consumed protocol capabilities under `requires.protocols`".to_string());
    }
    if let Some(protocols) = requires
        .get("protocols")
        .and_then(serde_json::Value::as_object)
    {
        for (protocol, requirement) in protocols {
            if requirement.get("generation").is_some() {
                return Err(format!(
                    "tool.manifest_retired_version: tool.json requires `{protocol}` generation, which the current contract does not define; remove `generation` and keep only the capability `features` this tool actually consumes"
                ));
            }
        }
    }
    Ok(())
}

fn validate_manifest(manifest: &ToolManifest) -> Result<(), String> {
    if manifest.schema != SCHEMA {
        return Err(format!("unsupported tool schema `{}`", manifest.schema));
    }
    if !is_valid_command(&manifest.command) {
        return Err(format!(
            "tool command `{}` must match ^[a-z][a-z0-9-]*$",
            manifest.command
        ));
    }
    if BUILTIN_COMMANDS.contains(&manifest.command.as_str()) {
        return Err(format!(
            "tool command `{}` conflicts with a built-in command",
            manifest.command
        ));
    }
    if manifest.name.trim().is_empty() {
        return Err("tool name must not be empty".to_string());
    }
    Version::parse(&manifest.version).map_err(|error| {
        format!(
            "tool version `{}` is not valid SemVer: {error}",
            manifest.version
        )
    })?;
    validate_requirements(&manifest.requires)
}

fn validate_requirements(requires: &Requirements) -> Result<(), String> {
    for (protocol, requirement) in &requires.protocols {
        if !crate::capabilities::REQUIRABLE_PROTOCOLS.contains(&protocol.as_str()) {
            return Err(format!(
                "tool.protocol_unsupported: tool requires unknown protocol `{protocol}`; this CLI reports {}. Remove the requirement or rebuild the tool against a reported protocol",
                crate::capabilities::REQUIRABLE_PROTOCOLS.join(", ")
            ));
        }
        let known = crate::capabilities::protocol_features(protocol).unwrap_or(&[]);
        let mut previous: Option<&str> = None;
        for feature in &requirement.features {
            if let Some(previous) = previous {
                if previous >= feature.as_str() {
                    return Err(format!(
                        "tool.manifest: `{protocol}` required features must be unique and sorted; found `{previous}` before `{feature}`"
                    ));
                }
            }
            previous = Some(feature.as_str());
            if !known.contains(&feature.as_str()) {
                let provided = if known.is_empty() {
                    "none".to_string()
                } else {
                    known.join(", ")
                };
                return Err(format!(
                    "tool.capability_missing: tool requires `{feature}` from `{protocol}`, which this CLI does not provide; provided capabilities: {provided}"
                ));
            }
        }
    }
    Ok(())
}

/// Bounded similarity check for a mistyped command candidate.
fn similar_command(requested: &str, candidate: &str) -> bool {
    if requested == candidate {
        return false;
    }
    let left: Vec<char> = requested.chars().collect();
    let right: Vec<char> = candidate.chars().collect();
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    for (row, left_char) in left.iter().enumerate() {
        let mut current = vec![row + 1];
        for (column, right_char) in right.iter().enumerate() {
            let cost = usize::from(left_char != right_char);
            current.push(
                (previous[column + 1] + 1)
                    .min(current[column] + 1)
                    .min(previous[column] + cost),
            );
        }
        previous = current;
    }
    previous[right.len()] <= 2
}

fn is_valid_command(command: &str) -> bool {
    let mut bytes = command.bytes();
    matches!(bytes.next(), Some(byte) if byte.is_ascii_lowercase())
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn relative_string(root: &Path, path: &Path) -> Result<String, String> {
    let relative = path
        .strip_prefix(root)
        .map_err(|_| "tool package path escaped its root".to_string())?;
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(part) => parts.push(
                part.to_str()
                    .ok_or_else(|| "tool package path is not valid UTF-8".to_string())?
                    .to_string(),
            ),
            _ => return Err("tool package path is not normalized".to_string()),
        }
    }
    if parts.is_empty() {
        return Err("tool package path is empty".to_string());
    }
    Ok(parts.join("/"))
}

fn safe_entrypoint(package_dir: &Path, entrypoint: &Path) -> Result<PathBuf, String> {
    if entrypoint.is_absolute() {
        return Err("tool entrypoint must be package-relative".to_string());
    }
    for component in entrypoint.components() {
        match component {
            Component::Normal(_) => {}
            Component::CurDir => {}
            _ => return Err("tool entrypoint must not escape the package".to_string()),
        }
    }
    let candidate = package_dir.join(entrypoint);
    let canonical = candidate.canonicalize().map_err(|error| {
        format!(
            "tool entrypoint `{}` cannot be opened: {error}",
            candidate.display()
        )
    })?;
    if !canonical.starts_with(package_dir) {
        return Err("tool entrypoint resolves outside the package".to_string());
    }
    if !canonical.is_file() {
        return Err("tool entrypoint is not a file".to_string());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if std::fs::metadata(&canonical)
            .map(|metadata| metadata.permissions().mode() & 0o111 == 0)
            .unwrap_or(true)
        {
            return Err("tool entrypoint is not executable".to_string());
        }
    }
    Ok(canonical)
}

fn collect_bundle(root: &Path, exclude_record: bool) -> Result<Vec<BundleEntry>, String> {
    if !root.is_dir() {
        return Err(format!(
            "tool package `{}` is not a directory",
            root.display()
        ));
    }
    let mut entries = Vec::new();
    let mut total = 0u64;
    for entry in walkdir::WalkDir::new(root)
        .follow_links(false)
        .sort_by_file_name()
    {
        let entry = entry.map_err(|error| format!("cannot walk tool package: {error}"))?;
        if entry.depth() == 0 {
            continue;
        }
        let path = relative_string(root, entry.path())?;
        if exclude_record && path == "record.json" {
            continue;
        }
        if entry.file_type().is_symlink() {
            return Err(format!(
                "tool package contains a symlink `{}`; symlinks are not installed",
                entry.path().display()
            ));
        }
        if entry.file_type().is_dir() {
            continue;
        }
        if !entry.file_type().is_file() {
            return Err(format!(
                "tool package contains special file `{}`",
                entry.path().display()
            ));
        }
        let size = entry
            .metadata()
            .map_err(|error| format!("cannot inspect `{}`: {error}", entry.path().display()))?
            .len();
        total = total
            .checked_add(size)
            .ok_or_else(|| "tool bundle size overflowed".to_string())?;
        if total > MAX_BUNDLE_BYTES {
            return Err(format!(
                "tool bundle exceeds the maximum size of {MAX_BUNDLE_BYTES} bytes"
            ));
        }
        if entries.len() >= MAX_BUNDLE_FILES {
            return Err(format!(
                "tool bundle exceeds the maximum of {MAX_BUNDLE_FILES} files"
            ));
        }
        entries.push(BundleEntry {
            path,
            size,
            sha256: hash_file(entry.path())?,
        });
    }
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(entries)
}

fn bundle_digest(entries: &[BundleEntry]) -> String {
    let mut hasher = Sha256::new();
    for entry in entries {
        hasher.update(entry.path.as_bytes());
        hasher.update([0u8]);
        hasher.update(entry.size.to_le_bytes());
        hasher.update(entry.sha256.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

fn copy_bundle(source: &Path, target: &Path, bundle: &[BundleEntry]) -> Result<(), String> {
    for entry in bundle {
        let destination = target.join(&entry.path);
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("cannot create `{}`: {error}", parent.display()))?;
        }
        std::fs::copy(source.join(&entry.path), &destination).map_err(|error| {
            format!(
                "cannot copy `{}` to `{}`: {error}",
                source.join(&entry.path).display(),
                destination.display()
            )
        })?;
    }
    Ok(())
}

/// `marqdo tool list`.
pub fn list(json: bool) -> i32 {
    match installed_records() {
        Ok(records) => {
            if json {
                let tools: Vec<serde_json::Value> = records
                    .iter()
                    .map(|record| {
                        serde_json::json!({
                            "command": record.command,
                            "name": record.name,
                            "version": record.version,
                            "bundle_files": record.bundle.len(),
                            "requires": record.requires,
                        })
                    })
                    .collect();
                println!(
                    "{}",
                    serde_json::json!({"command":"tool.list","success":true,"tools":tools})
                );
            } else if records.is_empty() {
                println!("no tools installed");
            } else {
                for record in records {
                    println!("{} {} ({})", record.command, record.version, record.name);
                }
            }
            0
        }
        Err(error) => {
            eprintln!("error: {error}");
            1
        }
    }
}

/// `marqdo tool remove <command>`.
pub fn remove(command: &str, json: bool) -> i32 {
    let result = (|| -> Result<(), String> {
        if !is_valid_command(command) {
            return Err(format!("invalid tool command `{command}`"));
        }
        let home = tool_home()?;
        let target = home.join(command);
        if !target.is_dir() {
            return Err(format!("tool `{command}` is not installed"));
        }
        let canonical_home = home
            .canonicalize()
            .map_err(|error| format!("cannot open tool home: {error}"))?;
        let canonical_target = target
            .canonicalize()
            .map_err(|error| format!("cannot open tool installation: {error}"))?;
        if canonical_target.parent() != Some(canonical_home.as_path()) {
            return Err("refusing to remove a path outside the tool home".to_string());
        }
        let trash =
            canonical_home.join(format!(".trash-{}-{}", std::process::id(), unique_suffix()));
        std::fs::rename(&canonical_target, &trash)
            .map_err(|error| format!("cannot detach tool `{command}`: {error}"))?;
        std::fs::remove_dir_all(&trash)
            .map_err(|error| format!("cannot remove tool `{command}`: {error}"))?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({"command":"tool.remove","success":true,"tool":command})
                );
            } else {
                println!("removed tool `{command}`");
            }
            0
        }
        Err(error) => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({"command":"tool.remove","success":false,"error":error})
                );
            } else {
                eprintln!("error: {error}");
            }
            1
        }
    }
}

/// Dispatch an unknown top-level command to a registered tool.
pub fn dispatch(args: &[OsString]) -> i32 {
    let Some(first) = args.first() else {
        eprintln!("error: missing command");
        return 2;
    };
    let command = first.to_string_lossy();
    if !is_valid_command(&command) || BUILTIN_COMMANDS.contains(&command.as_ref()) {
        eprintln!("error: invalid external command `{command}`");
        return 2;
    }
    let home = match tool_home() {
        Ok(home) => home,
        Err(error) => {
            eprintln!("error: {error}");
            return 2;
        }
    };
    let dir = home.join(command.as_ref());
    let record = match load_record(&dir) {
        Ok(record) => record,
        Err(error) if dir.exists() => {
            eprintln!("error: tool `{command}`: {error}");
            return 1;
        }
        Err(_) => {
            let candidates: Vec<marqdo_value::guidance::Candidate> = BUILTIN_COMMANDS
                .iter()
                .filter(|builtin| similar_command(command.as_ref(), builtin))
                .take(5)
                .map(|builtin| {
                    marqdo_value::guidance::Candidate::new(format!("marqdo {builtin}"))
                        .with_detail("built-in command")
                })
                .collect();
            let mut guidance = marqdo_value::guidance::Guidance::new(format!(
                "`{command}` is not a built-in command and no installed tool registers it; \
                 the CLI did not guess a near name"
            ))
            .with_retry(marqdo_value::guidance::RetrySafety::Conditional)
            .with_suggestion(marqdo_value::guidance::Suggestion::Inspect {
                applicability: marqdo_value::guidance::Applicability::Exact,
                message: "read the current command list".to_string(),
                argv: Some(vec!["marqdo".to_string(), "--help".to_string()]),
            })
            .with_suggestion(marqdo_value::guidance::Suggestion::ResolveDependency {
                applicability: marqdo_value::guidance::Applicability::Likely,
                message: "if this command belongs to a component, install its Tool bundle \
                          with `marqdo tool install <tool.json>`, then list installed tools \
                          with `marqdo tool list`; installation is not an authorization"
                    .to_string(),
            });
            if !candidates.is_empty() {
                guidance =
                    guidance.with_suggestion(marqdo_value::guidance::Suggestion::ChooseCandidate {
                        applicability: marqdo_value::guidance::Applicability::Likely,
                        message: "these real built-in commands are similar to the requested \
                                  name"
                            .to_string(),
                        candidates,
                    });
            }
            let diagnostic = marqdo_value::Diagnostic::error(
                marqdo_value::codes::CLI_UNKNOWN_COMMAND,
                None,
                format!("unknown command `{command}`"),
            )
            .with_guidance(guidance);
            eprint!("{}", crate::output::render_standalone(&diagnostic));
            return 2;
        }
    };
    if record.command != command {
        eprintln!("error: tool record does not match command `{command}`; reinstall it");
        return 1;
    }
    let bundle = match collect_bundle(&dir, true) {
        Ok(bundle) => bundle,
        Err(error) => {
            eprintln!("error: {error}");
            return 1;
        }
    };
    if bundle != record.bundle || bundle_digest(&bundle) != record.bundle_sha256 {
        eprintln!("error: tool `{command}` bundle hash mismatch; reinstall it");
        return 1;
    }
    let entrypoint = match safe_record_entrypoint(&record).and_then(|relative| {
        if bundle.iter().any(|entry| entry.path == relative) {
            Ok(dir.join(relative))
        } else {
            Err("tool entrypoint is not part of the verified bundle".to_string())
        }
    }) {
        Ok(entrypoint) => entrypoint,
        Err(error) => {
            eprintln!("error: {error}; reinstall it");
            return 1;
        }
    };
    let mut process = ProcessCommand::new(&entrypoint);
    process.args(&args[1..]);
    match std::env::current_exe() {
        Ok(bin) => {
            process.env("MARQDO_BIN", bin);
        }
        Err(error) => {
            eprintln!("error: cannot locate marqdo for tool `{command}`: {error}");
            return 1;
        }
    }
    match process.status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(error) => {
            eprintln!("error: cannot start tool `{command}`: {error}");
            1
        }
    }
}

fn safe_record_entrypoint(record: &ToolRecord) -> Result<String, String> {
    let path = record
        .entrypoint
        .to_str()
        .ok_or_else(|| "tool record entrypoint is not valid UTF-8".to_string())?;
    if record.entrypoint.is_absolute() || path.is_empty() {
        return Err("tool record entrypoint must be package-relative".to_string());
    }
    let mut parts = Vec::new();
    for component in record.entrypoint.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_str().unwrap_or_default()),
            _ => return Err("tool record entrypoint must not escape the package".to_string()),
        }
    }
    Ok(parts.join("/"))
}

fn installed_records() -> Result<Vec<ToolRecord>, String> {
    let home = tool_home()?;
    if !home.is_dir() {
        return Ok(Vec::new());
    }
    let mut records = BTreeMap::new();
    let entries = std::fs::read_dir(&home)
        .map_err(|error| format!("cannot read tool home `{}`: {error}", home.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("cannot read tool entry: {error}"))?;
        if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            continue;
        }
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if entry.path().join("record.json").is_file() {
            let record = load_record(&entry.path()).map_err(|error| {
                format!("tool `{}`: {error}", entry.file_name().to_string_lossy())
            })?;
            records.insert(record.command.clone(), record);
        }
    }
    Ok(records.into_values().collect())
}

fn load_record(dir: &Path) -> Result<ToolRecord, String> {
    let record_path = dir.join("record.json");
    let inspect = |path| {
        std::fs::symlink_metadata(path)
            .map_err(|error| format!("cannot inspect tool registration: {error}"))
    };
    if !inspect(dir)?.is_dir() || !inspect(record_path.as_path())?.is_file() {
        return Err("invalid tool registration path. Remove and reinstall the tool".to_string());
    }
    let text = std::fs::read_to_string(record_path)
        .map_err(|error| format!("tool record is missing: {error}"))?;
    let record: ToolRecord = serde_json::from_str(&text).map_err(|error| {
        format!("invalid or retired tool record: {error}. Remove and reinstall the tool")
    })?;
    if record.record_version != RECORD_VERSION {
        return Err(
            "tool record uses an unsupported format. Remove and reinstall the tool".to_string(),
        );
    }
    validate_requirements(&record.requires)
        .map_err(|error| format!("{error}. Remove and reinstall the tool"))?;
    Ok(record)
}

fn tool_home() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("MARQDO_TOOL_HOME") {
        return Ok(PathBuf::from(path));
    }
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .ok_or_else(|| "APPDATA is not set; set MARQDO_TOOL_HOME".to_string())?
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
            .ok_or_else(|| "HOME is not set; set MARQDO_TOOL_HOME".to_string())?
    };
    Ok(base.join("marqdo").join("tools"))
}

fn hash_file(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path)
        .map_err(|error| format!("cannot read `{}`: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    Ok(hex::encode(hasher.finalize()))
}

fn unique_suffix() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0)
}
