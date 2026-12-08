//! External CLI CLI Tool black-box tests (spec/cli-tool.md).
//!
//! The tool fixture is compiled with rustc from `tests/fixtures/tool_echo.rs`
//! rather than a shell script, so these tests run on Windows and macOS too.
#[path = "support/stdlib.rs"]
pub mod stdlib_support;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;

use sha2::Digest;

static COUNTER: AtomicU32 = AtomicU32::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "marqdo-tool-test-{}-{id}-{tag}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn cli(home: &Path, args: &[&str]) -> Output {
    stdlib_support::cli_command()
        .args(args)
        .env("MARQDO_TOOL_HOME", home)
        .output()
        .expect("run marqdo")
}

fn fixture_bytes() -> Option<&'static [u8]> {
    static BYTES: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    BYTES
        .get_or_init(|| {
            let source = Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()?
                .parent()?
                .join("tests/fixtures/tool_echo.rs");
            let output = std::env::temp_dir().join(format!(
                "marqdo-tool-fixture-{}{}",
                std::process::id(),
                std::env::consts::EXE_SUFFIX
            ));
            let status = Command::new("rustc")
                .args(["--edition", "2021", "-o"])
                .arg(&output)
                .arg(&source)
                .status()
                .ok()?;
            if !status.success() {
                return None;
            }
            let bytes = std::fs::read(&output).ok()?;
            let _ = std::fs::remove_file(&output);
            Some(bytes)
        })
        .as_deref()
}

fn write_tool(dir: &Path, command: &str, _script: &str) -> PathBuf {
    let bytes = fixture_bytes().expect("compile the portable tool fixture with rustc");
    let package = dir.join(format!("{command}-pkg"));
    std::fs::create_dir_all(package.join("bin")).unwrap();
    let entry = package
        .join("bin")
        .join(format!("{command}{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&entry, bytes).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = std::fs::metadata(&entry).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&entry, permissions).unwrap();
    }
    let entrypoint = format!("bin/{command}{}", std::env::consts::EXE_SUFFIX);
    let manifest = package.join("tool.json");
    std::fs::write(
        &manifest,
        format!(
            r#"{{"schema":"marqdo.cli-tool","name":"demo.{command}","version":"0.1.0","command":"{command}","entrypoint":"{entrypoint}","requires":{{}}}}"#
        ),
    )
    .unwrap();
    manifest
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/cli has a parent")
        .parent()
        .expect("crates has a parent")
        .to_path_buf()
}

/// Compile one of the checked-in independent consumer samples and package it
/// as a CLI Tool bundle. Sources live in `examples/tool-samples/` so
/// they are reviewable software, not hidden test strings.
fn write_sample_from_source(dir: &Path, command: &str) -> PathBuf {
    let root = repo_root();
    let source = root.join(format!("examples/tool-samples/{command}/src/main.rs"));
    let package = dir.join(format!("{command}-pkg"));
    std::fs::create_dir_all(package.join("bin")).unwrap();
    let entry = package
        .join("bin")
        .join(format!("{command}{}", std::env::consts::EXE_SUFFIX));
    let status = Command::new("rustc")
        .args(["--edition", "2021", "-o"])
        .arg(&entry)
        .arg(&source)
        .status()
        .expect("run rustc for the sample tool");
    assert!(status.success(), "rustc failed for {command}");
    let manifest = package.join("tool.json");
    let template = root.join(format!("examples/tool-samples/{command}/tool.json"));
    let mut document: serde_json::Value =
        serde_json::from_slice(&std::fs::read(template).unwrap()).unwrap();
    document["entrypoint"] =
        serde_json::json!(format!("bin/{command}{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&manifest, document.to_string()).unwrap();
    manifest
}

#[test]
fn independent_sample_tools_consume_public_analysis_and_observation() {
    if stdlib_support::try_bundle_dir().is_none() {
        eprintln!("SKIP: this case exercises a stdlib surface; run it in the combination lane with an external Bundle");
        return;
    }
    let dir = TempDir::new("samples");
    let home = dir.path().join("home");
    let analysis = dir.path().join("analysis.json");
    let trace = dir.path().join("trace.json");
    let root = repo_root();

    let check = stdlib_support::cli_command()
        .args([
            "check",
            "examples/multi-module/index.mq.md",
            "--refs",
            "--emit",
        ])
        .arg(&analysis)
        .current_dir(&root)
        .output()
        .expect("run check");
    assert!(check.status.success(), "check failed: {}", stderr(&check));
    let run = stdlib_support::cli_command()
        .args([
            "run",
            "examples/multi-module/index.mq.md",
            "--observation-file",
        ])
        .arg(&trace)
        .current_dir(&root)
        .output()
        .expect("run");
    assert!(run.status.success(), "run failed: {}", stderr(&run));

    // None of these names exists in the CLI: dispatch must come from the
    // installed generic tool registry.
    for command in ["sample-view", "sample-knowledge", "sample-proof"] {
        let unknown = cli(&home, &[command]);
        assert_eq!(unknown.status.code(), Some(2), "{command} must be unknown");
        assert!(stderr(&unknown).contains("unknown command"));
        let manifest = write_sample_from_source(dir.path(), command);
        let install = cli(&home, &["tool", "install", manifest.to_str().unwrap()]);
        assert_eq!(
            install.status.code(),
            Some(0),
            "{command}: {}",
            stderr(&install)
        );
    }

    let view = cli(
        &home,
        &["sample-view", "--analysis", analysis.to_str().unwrap()],
    );
    assert_eq!(view.status.code(), Some(0), "{}", stderr(&view));
    let text = stdout(&view);
    assert!(
        text.contains("sample-view schema=marqdo.analysis version=4"),
        "{text}"
    );
    assert!(text.contains("modules="), "{text}");

    let knowledge = cli(
        &home,
        &["sample-knowledge", "--analysis", analysis.to_str().unwrap()],
    );
    assert_eq!(knowledge.status.code(), Some(0), "{}", stderr(&knowledge));
    let text = stdout(&knowledge);
    assert!(
        text.contains("sample-knowledge schema=marqdo.analysis version=4"),
        "{text}"
    );
    assert!(text.contains("reference_sets="), "{text}");

    let proof = cli(
        &home,
        &[
            "sample-proof",
            "--analysis",
            analysis.to_str().unwrap(),
            "--observation",
            trace.to_str().unwrap(),
        ],
    );
    assert_eq!(proof.status.code(), Some(0), "{}", stderr(&proof));
    let text = stdout(&proof);
    let digest = format!(
        "sha256:{:x}",
        sha2::Sha256::digest(std::fs::read(&analysis).unwrap())
    );
    assert!(
        text.contains(&format!("sample-proof claimed_digest={digest}")),
        "{text}"
    );

    for command in ["sample-view", "sample-knowledge", "sample-proof"] {
        let removed = cli(&home, &["tool", "remove", command]);
        assert_eq!(removed.status.code(), Some(0), "{}", stderr(&removed));
    }
}

#[test]
fn install_dispatch_list_remove_without_core_knowledge_of_the_name() {
    let dir = TempDir::new("roundtrip");
    let home = dir.path().join("home");
    let manifest = write_tool(
        dir.path(),
        "benchmark",
        "#!/bin/sh\nfor a in \"$@\"; do printf 'arg=%s\\n' \"$a\"; done\nexit 7\n",
    );

    let install = cli(&home, &["tool", "install", manifest.to_str().unwrap()]);
    assert_eq!(install.status.code(), Some(0), "{}", stderr(&install));

    let listed = cli(&home, &["tool", "list"]);
    assert!(stdout(&listed).contains("benchmark 0.1.0"));

    let output = cli(&home, &["benchmark", "run", ".", "空格"]);
    assert_eq!(output.status.code(), Some(7));
    let text = stdout(&output);
    assert!(text.contains("arg=run"));
    assert!(text.contains("arg=."));
    assert!(text.contains("arg=空格"));
    assert!(text.contains("bin=true"));

    let removed = cli(&home, &["tool", "remove", "benchmark"]);
    assert_eq!(removed.status.code(), Some(0));
    let unknown = cli(&home, &["benchmark"]);
    assert_eq!(unknown.status.code(), Some(2));
    assert!(stderr(&unknown).contains("unknown command"));
}

#[test]
fn invalid_manifests_and_path_escapes_are_rejected() {
    let dir = TempDir::new("invalid");
    let home = dir.path().join("home");
    let manifest = write_tool(dir.path(), "lintx", "#!/bin/sh\nexit 0\n");

    let builtin = std::fs::read_to_string(&manifest)
        .unwrap()
        .replace("\"command\":\"lintx\"", "\"command\":\"run\"");
    let builtin_manifest = dir.path().join("builtin.json");
    std::fs::write(&builtin_manifest, builtin).unwrap();
    let output = cli(
        &home,
        &["tool", "install", builtin_manifest.to_str().unwrap()],
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("built-in"));

    let traversal = std::fs::read_to_string(&manifest).unwrap().replace(
        &format!("bin/lintx{}", std::env::consts::EXE_SUFFIX),
        "../outside",
    );
    let traversal_manifest = dir.path().join("traversal.json");
    std::fs::write(&traversal_manifest, traversal).unwrap();
    let output = cli(
        &home,
        &["tool", "install", traversal_manifest.to_str().unwrap()],
    );
    assert_eq!(output.status.code(), Some(1));

    let retired = std::fs::read_to_string(&manifest).unwrap().replace(
        "\"schema\":\"marqdo.cli-tool\"",
        "\"schema\":\"marqdo.cli-tool\",\"schema_version\":2",
    );
    let retired_manifest = dir.path().join("retired.json");
    std::fs::write(&retired_manifest, retired).unwrap();
    let output = cli(
        &home,
        &["tool", "install", retired_manifest.to_str().unwrap()],
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("tool.manifest_retired_version"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn tampered_binary_and_path_hijack_are_not_executed() {
    let dir = TempDir::new("security");
    let home = dir.path().join("home");
    let manifest = write_tool(dir.path(), "custom-abc", "#!/bin/sh\nexit 0\n");
    assert_eq!(
        cli(&home, &["tool", "install", manifest.to_str().unwrap()])
            .status
            .code(),
        Some(0)
    );
    let installed = home
        .join("custom-abc")
        .join("bin")
        .join(format!("custom-abc{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&installed, "#!/bin/sh\nexit 99\n").unwrap();
    let tampered = cli(&home, &["custom-abc"]);
    assert_eq!(tampered.status.code(), Some(1));
    assert!(stderr(&tampered).contains("hash mismatch"));

    // A PATH program with the marqdo prefix is not implicitly a tool.
    let path_dir = dir.path().join("path");
    std::fs::create_dir_all(&path_dir).unwrap();
    let hijack = path_dir.join(format!("marqdo-hijack{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&hijack, b"not a registered tool").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = std::fs::metadata(&hijack).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&hijack, permissions).unwrap();
    }
    let output = stdlib_support::cli_command()
        .arg("hijack")
        .env("MARQDO_TOOL_HOME", &home)
        .env("PATH", &path_dir)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("unknown command"));
}

#[test]
fn tool_requires_are_capability_only_and_reject_retired_version_members() {
    use serde_json::json;

    let dir = TempDir::new("protocols");
    let home = dir.path().join("home");
    let manifest = write_tool(dir.path(), "proto", "");
    let mut document: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    for (requires, expected) in [
        // Retired exact-integer requirements are not dual-read.
        (json!({"analysis": [4]}), "invalid tool.json"),
        (json!({"analysis": 4}), "invalid tool.json"),
        (json!({"observation": 2}), "invalid tool.json"),
        // The retired versioned requirement shapes are named, not ignored.
        (json!({"api_revision": 1}), "tool.manifest_retired_version"),
        (
            json!({"protocols": {"marqdo.analysis": {"generation": 4}}}),
            "tool.manifest_retired_version",
        ),
        // Unknown protocol identity.
        (
            json!({"protocols": {"marqdo.unknown": {}}}),
            "tool.protocol_unsupported",
        ),
        // Required capability that this build does not provide.
        (
            json!({"protocols": {"marqdo.analysis": {
                "features": ["marqdo.analysis.not_a_real_capability"]
            }}}),
            "tool.capability_missing",
        ),
        // Canonical feature order is unique and sorted.
        (
            json!({"protocols": {"marqdo.analysis": {
                "features": ["marqdo.diagnostic.guidance", "marqdo.analysis.document_ast"]
            }}}),
            "tool.manifest",
        ),
    ] {
        document["requires"] = requires;
        std::fs::write(&manifest, document.to_string()).unwrap();
        let output = cli(&home, &["tool", "install", manifest.to_str().unwrap()]);
        assert_eq!(output.status.code(), Some(1));
        assert!(stderr(&output).contains(expected), "{}", stderr(&output));
    }

    // A top-level `schema_version` is the retired manifest contract.
    document["requires"] = json!({});
    document["schema_version"] = json!(2);
    std::fs::write(&manifest, document.to_string()).unwrap();
    let output = cli(&home, &["tool", "install", manifest.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("tool.manifest_retired_version"),
        "{}",
        stderr(&output)
    );
    document.as_object_mut().unwrap().remove("schema_version");

    document.as_object_mut().unwrap().remove("requires");
    document["compatibility"] = json!({"analysis": [2, 3]});
    std::fs::write(&manifest, document.to_string()).unwrap();
    let output = cli(&home, &["tool", "install", manifest.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("invalid tool.json"));

    document.as_object_mut().unwrap().remove("compatibility");
    // A tool that needs no protocol capability declares an empty requirement;
    // one that uses a protocol names the identities and exact features only.
    document["requires"] = json!({});
    std::fs::write(&manifest, document.to_string()).unwrap();
    let output = cli(&home, &["tool", "install", manifest.to_str().unwrap()]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(cli(&home, &["proto"]).status.code(), Some(7));
    assert!(cli(&home, &["tool", "remove", "proto"]).status.success());

    for requires in [
        // Declaring the protocol identity alone requires the core contract.
        json!({"protocols": {"marqdo.analysis": {}}}),
        // Declaring features requires exactly those capabilities.
        json!({"protocols": {
            "marqdo.analysis": {
                "features": ["marqdo.analysis.document_ast", "marqdo.diagnostic.guidance"]
            },
            "marqdo.observation": {
                "features": ["marqdo.observation.lifecycle"]
            }
        }}),
    ] {
        document["requires"] = requires;
        std::fs::write(&manifest, document.to_string()).unwrap();
        let output = cli(&home, &["tool", "install", manifest.to_str().unwrap()]);
        assert!(output.status.success(), "{}", stderr(&output));
        assert_eq!(cli(&home, &["proto"]).status.code(), Some(7));
        let record = home.join("proto/record.json");
        let installed: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
        for retired in ["schema_version", "api_revision"] {
            assert!(
                installed.get(retired).is_none(),
                "installed record must not keep {retired}"
            );
        }
        let mut value = installed.clone();
        value["requires"] = json!({"protocols": {"marqdo.analysis": {"generation": 4}}});
        std::fs::write(&record, value.to_string()).unwrap();
        let output = cli(&home, &["proto"]);
        assert_eq!(output.status.code(), Some(1));
        assert!(stderr(&output).contains("Remove and reinstall"));
        assert!(cli(&home, &["tool", "remove", "proto"]).status.success());
    }
}

#[test]
fn tampering_any_bundle_file_or_adding_an_unlisted_file_is_rejected() {
    let dir = TempDir::new("bundle");
    let home = dir.path().join("home");
    let manifest = write_tool(dir.path(), "bundletool", "#!/bin/sh\nprintf 'entry\\n'\n");
    let package = manifest.parent().unwrap();
    std::fs::create_dir_all(package.join("lib")).unwrap();
    std::fs::write(package.join("lib/helper.sh"), "echo helper\n").unwrap();

    let install = cli(&home, &["tool", "install", manifest.to_str().unwrap()]);
    assert_eq!(install.status.code(), Some(0), "{}", stderr(&install));
    let installed = home.join("bundletool");

    // Tamper with a non-entry file only.
    std::fs::write(installed.join("lib/helper.sh"), "echo tampered\n").unwrap();
    let run = cli(&home, &["bundletool"]);
    assert_eq!(run.status.code(), Some(1));
    assert!(
        stderr(&run).contains("bundle hash mismatch"),
        "{}",
        stderr(&run)
    );

    // Reinstall, then add an unlisted file.
    assert_eq!(
        cli(&home, &["tool", "remove", "bundletool"]).status.code(),
        Some(0)
    );
    let install = cli(&home, &["tool", "install", manifest.to_str().unwrap()]);
    assert_eq!(install.status.code(), Some(0));
    std::fs::write(installed.join("lib/extra.sh"), "echo extra\n").unwrap();
    let run = cli(&home, &["bundletool"]);
    assert_eq!(run.status.code(), Some(1));
    assert!(
        stderr(&run).contains("bundle hash mismatch"),
        "{}",
        stderr(&run)
    );
}

#[test]
fn a_root_record_json_in_the_source_package_is_rejected() {
    let dir = TempDir::new("reserved-record");
    let home = dir.path().join("home");
    let manifest = write_tool(dir.path(), "reserved", "#!/bin/sh\nexit 0\n");
    let package = manifest.parent().unwrap();
    std::fs::write(package.join("record.json"), "{}").unwrap();
    let output = cli(&home, &["tool", "install", manifest.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("must not contain a root record.json"));
}
