//! Offline installed-environment report (`marqdo inspect --environment`).
//!
//! This is the stable machine-readable diagnostic export required by
//! marqdo-cli#26 §9.2 / marqdo#56 §9.4. It reads only installed identity and
//! process-platform facts:
//!
//! * it never executes project code, opens a provider session, loads a plugin
//!   or accesses the network;
//! * it never prints credentials, Analysis/source content, user data or
//!   absolute host paths;
//! * a degraded installation is reported as data (`status` + stable
//!   `diagnostics[].code`) instead of being hidden.
//!
//! The report schema is `marqdo.environment` version 1. It is intentionally
//! separate from the Analysis/Observation/CLI-Tool protocols: it describes the
//! installation used for feedback, not a project.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use marqdo_value::codes;

use crate::output;

/// Stable protocol identity.
///
/// There is no revision or generation member: `marqdo.environment` names the
/// one current report contract, and capability growth is reported as named
/// facts (ADR-0077).
pub const SCHEMA: &str = "marqdo.environment";

/// Build-time source commit, when the release build supplied one.
const BUILD_SOURCE_SHA: Option<&str> = option_env!("MARQDO_BUILD_SOURCE_SHA");

/// Upper bound for reading the adjacent worker's offline build identity.
///
/// The command prints one small JSON line; the bound keeps a replaced or
/// broken sibling binary from hanging the diagnostic export.
const WORKER_BUILD_INFO_TIMEOUT: Duration = Duration::from_millis(750);

/// Build the complete environment report.
pub fn report() -> Value {
    let mut diagnostics: Vec<Value> = Vec::new();
    let producer = producer_json();
    let platform = platform_json();
    let worker = worker_json(&mut diagnostics);
    let bundle = bundle_json(&mut diagnostics);
    json!({
        "schema": SCHEMA,
        "producer": producer,
        "platform": platform,
        "worker": worker,
        "bundle": bundle,
        "protocols": protocols_json(),
        "diagnostics": diagnostics,
    })
}

/// Print the report and return the process exit code.
///
/// Emitting a report always succeeds: a degraded installation is data, not a
/// command failure. Usage errors (for example combining `--environment` with a
/// project-inspection flag) are rejected by the argument parser before this
/// function runs.
pub fn emit(json_output: bool) -> i32 {
    let report = report();
    if json_output {
        output::print_json(&report);
        return 0;
    }
    let producer = &report["producer"];
    let source = producer["source"]["sha"].as_str().unwrap_or("unavailable");
    println!(
        "marqdo {} (source {source})",
        producer["version"].as_str().unwrap_or("unknown")
    );
    let platform = &report["platform"];
    println!(
        "platform: {}/{} ({})",
        platform["os"].as_str().unwrap_or("unknown"),
        platform["arch"].as_str().unwrap_or("unknown"),
        platform["family"].as_str().unwrap_or("unknown")
    );
    if let Some(libc) = platform["libc"].as_object() {
        let version = libc.get("version").and_then(Value::as_str).unwrap_or("");
        println!(
            "libc: {}{}",
            libc.get("family")
                .and_then(Value::as_str)
                .unwrap_or("unknown"),
            if version.is_empty() {
                String::new()
            } else {
                format!(" {version}")
            }
        );
    }
    println!(
        "worker: {}",
        report["worker"]["status"].as_str().unwrap_or("unknown")
    );
    let bundle = &report["bundle"];
    match bundle["status"].as_str().unwrap_or("unknown") {
        "verified" => println!(
            "bundle: {} {} (tree {})",
            bundle["name"].as_str().unwrap_or("unknown"),
            bundle["version"].as_str().unwrap_or("unknown"),
            bundle["tree_digest"].as_str().unwrap_or("unknown")
        ),
        status => println!("bundle: {status}"),
    }
    let protocols = &report["protocols"];
    let capability_count = |protocol: &str| {
        protocols[protocol]["features"]
            .as_array()
            .map(Vec::len)
            .unwrap_or(0)
    };
    println!(
        "protocols: analysis={} observation={} cli-tool={} diagnostic={} plugin-abi={} provider-manifest={} lock={}",
        capability_count("marqdo.analysis"),
        capability_count("marqdo.observation"),
        capability_count("marqdo.cli-tool"),
        capability_count("marqdo.diagnostic"),
        protocols["plugin_abi"]["version"].as_str().unwrap_or("unknown"),
        protocols["provider_manifest"],
        protocols["package_lock"]
    );
    let diagnostics = report["diagnostics"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if diagnostics.is_empty() {
        println!("diagnostics: none");
    } else {
        for diagnostic in diagnostics {
            println!(
                "diagnostics: [{}] {}",
                diagnostic["code"].as_str().unwrap_or("unknown"),
                diagnostic["message"].as_str().unwrap_or("")
            );
        }
    }
    0
}

fn producer_json() -> Value {
    let source = match BUILD_SOURCE_SHA {
        Some(sha) => json!({"sha": sha, "origin": "embedded"}),
        None => json!({"sha": null, "origin": "unavailable"}),
    };
    json!({
        "name": "marqdo",
        "version": env!("CARGO_PKG_VERSION"),
        "source": source,
    })
}

fn platform_json() -> Value {
    let capabilities = marqdo_sandbox::PlatformCapabilities::detect();
    json!({
        "os": capabilities.os,
        "arch": capabilities.arch,
        "family": std::env::consts::FAMILY,
        "libc": libc_json(),
        "strict": serde_json::to_value(capabilities.strict).unwrap_or(Value::Null),
        "worker_processes": capabilities.worker_processes,
    })
}

fn libc_json() -> Value {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        // SAFETY: `gnu_get_libc_version` returns a pointer to a static
        // NUL-terminated string owned by the C library for the process
        // lifetime; it is copied immediately and never retained.
        let version = unsafe {
            let pointer = libc::gnu_get_libc_version();
            if pointer.is_null() {
                None
            } else {
                Some(
                    std::ffi::CStr::from_ptr(pointer)
                        .to_string_lossy()
                        .into_owned(),
                )
            }
        };
        json!({"family": "glibc", "version": version})
    }
    #[cfg(target_env = "musl")]
    {
        json!({"family": "musl", "version": null})
    }
    #[cfg(not(any(all(target_os = "linux", target_env = "gnu"), target_env = "musl")))]
    {
        Value::Null
    }
}

fn sibling_program(name: &str) -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let directory = executable.parent()?;
    let file_name = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    let candidate = directory.join(file_name);
    candidate.is_file().then_some(candidate)
}

fn worker_json(diagnostics: &mut Vec<Value>) -> Value {
    let Some(worker) = sibling_program("marqdo-provider-worker") else {
        return json!({
            "name": "marqdo-provider-worker",
            "status": "absent",
            "version": null,
            "source_sha": null,
        });
    };
    match read_worker_build_info(&worker) {
        Ok((version, source_sha)) => json!({
            "name": "marqdo-provider-worker",
            "status": "present",
            "version": version,
            "source_sha": source_sha,
        }),
        Err(reason) => {
            diagnostics.push(json!({
                "code": codes::ENV_WORKER_INFO_UNAVAILABLE,
                "message": "the adjacent provider worker did not report its offline build identity",
                "detail": reason,
            }));
            json!({
                "name": "marqdo-provider-worker",
                "status": "present",
                "version": null,
                "source_sha": null,
            })
        }
    }
}

/// Read the worker's single-shot `--build-info` document.
///
/// Only the version and a validated source SHA are retained; no path or
/// environment value is projected. The child is bounded and killed if the
/// installed binary does not answer in time.
fn read_worker_build_info(worker: &Path) -> Result<(String, Option<String>), String> {
    let mut child = Command::new(worker)
        .arg("--build-info")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("cannot execute the adjacent provider worker: {error}"))?;
    let deadline = Instant::now() + WORKER_BUILD_INFO_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return Err("the adjacent provider worker rejected `--build-info`".to_string());
                }
                break;
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("the adjacent provider worker did not answer in time".to_string());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => return Err(format!("cannot wait for the provider worker: {error}")),
        }
    }
    let mut output = String::new();
    child
        .stdout
        .take()
        .ok_or_else(|| "the provider worker produced no output".to_string())?
        .read_to_string(&mut output)
        .map_err(|error| format!("cannot read the provider worker output: {error}"))?;
    let value: Value = serde_json::from_str(output.trim())
        .map_err(|_| "the provider worker output is not one JSON document".to_string())?;
    if value.get("schema").and_then(Value::as_str) != Some("marqdo.build-info")
        || value.get("schema_version").and_then(Value::as_u64) != Some(1)
        || value.get("product").and_then(Value::as_str) != Some("marqdo-provider-worker")
    {
        return Err("the provider worker build identity is not a current document".to_string());
    }
    let version = value
        .get("version")
        .and_then(Value::as_str)
        .filter(|version| !version.is_empty())
        .ok_or_else(|| "the provider worker build identity has no version".to_string())?
        .to_string();
    let source_sha = match value.get("source_sha") {
        Some(Value::Null) | None => None,
        Some(Value::String(sha)) if is_source_sha(sha) => Some(sha.clone()),
        Some(_) => {
            return Err(
                "the provider worker build identity has an invalid source commit".to_string(),
            )
        }
    };
    Ok((version, source_sha))
}

fn is_source_sha(sha: &str) -> bool {
    sha.len() == 40
        && sha
            .chars()
            .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase())
}

fn bundle_json(diagnostics: &mut Vec<Value>) -> Value {
    let origin = if std::env::var_os(crate::stdlib::STDLIB_DIR_ENV).is_some() {
        "explicit-env"
    } else {
        "sibling"
    };
    match crate::stdlib::StdlibBundle::discover() {
        Ok(Some(bundle)) => json!({
            "status": "verified",
            "origin": origin,
            "name": bundle.name(),
            "version": bundle.version(),
            "tree_digest": bundle.digest(),
            "instance_id": bundle.instance_id(),
        }),
        Ok(None) => json!({
            "status": "absent",
            "origin": null,
            "name": null,
            "version": null,
            "tree_digest": null,
            "instance_id": null,
        }),
        Err(error) => {
            let (code, message) = categorize_bundle_error(&error);
            diagnostics.push(json!({"code": code, "message": message}));
            json!({
                "status": "invalid",
                "origin": origin,
                "name": null,
                "version": null,
                "tree_digest": null,
                "instance_id": null,
            })
        }
    }
}

/// Map one bundle load failure to a stable code and a path-free message.
///
/// The raw loader error can contain an absolute host path, so it is never
/// projected: diagnostics carry a stable code and a fixed message.
fn categorize_bundle_error(error: &str) -> (&'static str, &'static str) {
    if error.contains("digest mismatch") || error.contains("alias metadata digest") {
        (
            codes::ENV_STDLIB_DIGEST_MISMATCH,
            "the installed stdlib Bundle does not match its declared digest",
        )
    } else if error.contains("cannot read")
        || error.contains("cannot open")
        || error.contains("cannot open stdlib directory")
    {
        (
            codes::ENV_STDLIB_UNREADABLE,
            "the installed stdlib Bundle cannot be read",
        )
    } else {
        (
            codes::ENV_STDLIB_INVALID,
            "the installed stdlib Bundle is not a current verified Bundle",
        )
    }
}

fn protocols_json() -> Value {
    // The capability report is owned by `capabilities`: one list feeds both the
    // offline report and Tool requirement validation.
    crate::capabilities::protocols_json()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_is_one_current_document() {
        let report = report();
        assert_eq!(report["schema"], SCHEMA);
        assert!(!report.as_object().unwrap().contains_key("schema_version"));
        assert_eq!(report["producer"]["name"], "marqdo");
        assert_eq!(report["producer"]["version"], env!("CARGO_PKG_VERSION"));
        assert!(report["platform"]["os"].is_string());
        assert!(report["protocols"]["marqdo.analysis"]["features"].is_array());
        assert!(!report["protocols"]["marqdo.analysis"]
            .as_object()
            .unwrap()
            .contains_key("generation"));
        assert!(report["protocols"]["package_lock"].is_number());
        assert!(report["diagnostics"].is_array());
    }

    #[test]
    fn report_never_projects_absolute_host_paths_or_secrets() {
        let text = serde_json::to_string(&report()).unwrap();
        assert!(!text.contains("/root/"), "{text}");
        assert!(!text.contains("\\Users\\"), "{text}");
        assert!(!text.contains("token"), "{text}");
        assert!(!text.contains("api_key"), "{text}");
        assert!(!text.contains("secret"), "{text}");
    }

    #[test]
    fn bundle_failures_map_to_stable_path_free_codes() {
        let (code, message) =
            categorize_bundle_error("stdlib digest mismatch: declared sha256:aa, actual sha256:bb");
        assert_eq!(code, codes::ENV_STDLIB_DIGEST_MISMATCH);
        assert!(!message.contains('/'));
        let (code, _) = categorize_bundle_error("cannot read `/root/private/stdlib.json`: denied");
        assert_eq!(code, codes::ENV_STDLIB_UNREADABLE);
        let (code, _) = categorize_bundle_error("`/root/x` has no name");
        assert_eq!(code, codes::ENV_STDLIB_INVALID);
    }

    #[test]
    fn source_sha_validation_is_strict() {
        assert!(is_source_sha("63776735e924ade279cdf59d5c733dc24bfdabbb"));
        assert!(!is_source_sha("6377673"));
        assert!(!is_source_sha("63776735E924ADE279CDF59D5C733DC24BFDABBB"));
        assert!(!is_source_sha("zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz"));
    }
}
