#!/usr/bin/env python3
"""Build the Marqdo release archive from a clean, pinned commit.

The archive is deterministic (sorted entries, commit timestamp, uid/gid 0) and
contains the CLI, the provider worker helper (same directory, same target), the
licenses/changelog/compatibility matrix, the public specs, the developer docs,
the runnable examples, the public protocol consumers and the stdlib Bundle that
`--stdlib-dir` names.

The stdlib Bundle is one required, explicit build input (ADR-0070): a missing
directory, missing manifest, tree/alias digest mismatch or pin mismatch fails
before anything is staged. An optional `--bundle-pin` also records the pinned
source commit in `RELEASE_INFO.json.stdlib.source`.

It refuses to package a dirty tree, a version that does not match the Cargo
workspace, or a HEAD that differs from `--source-sha`, and it fails if the
example extension artifacts cannot be built on the host. Nothing here publishes
anything; tagging is a separate reviewed step.

Usage (from the repository root, after
`cargo build --release --locked -p marqdo-cli -p marqdo-provider-worker`):

    python3 tools/release/package.py \
        --source-sha "$(git rev-parse HEAD)" \
        --version 3.1.0-beta.1 \
        --stdlib-dir stdlib \
        --bundle-pin tools/stdlib/bundle-pin.json
"""

from __future__ import annotations

import argparse
import gzip
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tarfile
import zipfile
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BINARIES = ("marqdo", "marqdo-provider-worker")
TARGET_ARCHIVES = {
    "x86_64-unknown-linux-gnu": "tar.gz",
    "x86_64-pc-windows-msvc": "zip",
    "aarch64-apple-darwin": "tar.gz",
}
PRODUCT_STDLIB_FILES = ("stdlib.json", "io.mq.md", "io/console.mq.md")
EXAMPLES_WITH_BUILD = (
    "plugin-demo",
    "plugin-multi-export",
    "provider-demo",
    "math-backend",
)

sys.path.insert(0, str(ROOT / "tools" / "stdlib"))
import bundle as stdlib_bundle  # noqa: E402


def fail(message: str) -> "NoReturn":
    print(f"package: error: {message}", file=sys.stderr)
    raise SystemExit(1)


def run(command: list[str], **kwargs) -> subprocess.CompletedProcess:
    return subprocess.run(command, check=True, text=True, **kwargs)


def git(*args: str) -> str:
    return run(["git", *args], cwd=ROOT, capture_output=True).stdout.strip()


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def stdlib_tree_digest(root: Path) -> str:
    """Canonical stdlib tree digest, byte-identical to the CLI loader.

    The algorithm lives in `tools/stdlib/bundle.py` (ADR-0070); `root` is the
    explicit `--stdlib-dir` input, never an implicit checkout path.
    """
    return stdlib_bundle.tree_digest(root)


def stdlib_aliases_digest(manifest: dict) -> str:
    """Canonical public-alias digest, byte-identical to the CLI loader."""
    return stdlib_bundle.aliases_digest(manifest)


def verify_stdlib(root: Path, pin_path: Path | None = None) -> dict:
    """Validate the explicit Bundle root and return the RELEASE_INFO record."""
    root = Path(root)
    try:
        record = stdlib_bundle.verify(root)
        stdlib_bundle.require_files(record, PRODUCT_STDLIB_FILES)
        if record["aliases_digest"] is None:
            raise stdlib_bundle.BundleError(
                f"{root / 'stdlib.json'} declares no aliases_digest"
            )
        info = {
            "name": record["name"],
            "version": record["version"],
            "tree_digest": record["tree_digest"],
            "aliases_digest": record["aliases_digest"],
            "file_count": record["file_count"],
            "files": record["files"],
        }
        if pin_path is not None:
            pin = stdlib_bundle.load_pin(pin_path)
            stdlib_bundle.verify_pin(record, pin)
            source = pin["source"]
            info["source"] = {
                "kind": source.get("kind"),
                "repository": source.get("repository"),
                "commit": source.get("commit"),
                "path": source.get("path"),
            }
        return info
    except stdlib_bundle.BundleError as error:
        fail(str(error))


def host_target() -> str:
    out = run(["rustc", "-vV"], capture_output=True).stdout
    for line in out.splitlines():
        if line.startswith("host: "):
            return line[len("host: ") :]
    fail("rustc -vV has no host line")


def workspace_version() -> str:
    metadata = json.loads(
        run(
            ["cargo", "metadata", "--no-deps", "--format-version", "1", "--offline"],
            cwd=ROOT,
            capture_output=True,
        ).stdout
    )
    for package in metadata["packages"]:
        if package["name"] == "marqdo-cli":
            return package["version"]
    fail("cargo metadata has no marqdo-cli package")


def toolchain() -> dict:
    rustc = run(["rustc", "-vV"], capture_output=True).stdout
    release = ""
    commit = ""
    for line in rustc.splitlines():
        if line.startswith("release: "):
            release = line[len("release: ") :]
        elif line.startswith("commit-hash: "):
            commit = line[len("commit-hash: ") :]
    cargo = run(["cargo", "--version"], capture_output=True).stdout.strip()
    return {"rustc": release, "rustc_commit": commit, "cargo": cargo}


def check_clean(source_sha: str) -> None:
    head = git("rev-parse", "HEAD")
    if head != source_sha:
        fail(f"HEAD {head} does not match --source-sha {source_sha}")
    status = git("status", "--porcelain")
    allowed = [
        line
        for line in status.splitlines()
        if not (line.startswith("?? dist/") or line.startswith("!! dist/"))
    ]
    if allowed:
        fail("working tree is not clean:\n" + "\n".join(allowed))


def build_examples() -> dict:
    outputs = {}
    for name in EXAMPLES_WITH_BUILD:
        script = ROOT / "examples" / name / "build.sh"
        run(["bash", str(script)], cwd=ROOT)
        outputs[name] = ROOT / "examples" / name / "build"
        for path in sorted(outputs[name].rglob("*")):
            if path.is_file():
                outputs.setdefault("files", {})[str(path.relative_to(ROOT))] = sha256_file(path)
    return outputs


def copy_tree(source: Path, destination: Path) -> None:
    shutil.copytree(source, destination, dirs_exist_ok=True)


def verify_binary_identity(
    binary: Path, version: str, source_sha: str, stdlib_info: dict | None
) -> None:
    """Prove the staged binaries embed the release commit and shipped Bundle.

    `inspect --environment` is the same offline report users export for
    feedback (marqdo-cli#26 §9.2). The archive is not allowed to claim a source
    commit it was not built from, so packaging fails closed when the release
    build did not receive `MARQDO_BUILD_SOURCE_SHA` (marqdo-cli#20).
    """
    env = dict(os.environ)
    env.pop("MARQDO_STDLIB_DIR", None)
    result = subprocess.run(
        [str(binary), "inspect", "--environment", "--json"],
        cwd=binary.parent,
        env=env,
        capture_output=True,
        text=True,
        timeout=60,
    )
    if result.returncode != 0:
        fail(
            "the staged marqdo binary cannot report its environment: "
            f"exit {result.returncode}\n{result.stderr}"
        )
    try:
        report = json.loads(result.stdout)
    except json.JSONDecodeError as error:
        fail(f"the staged environment report is not JSON: {error}\n{result.stdout}")
    if report.get("schema") != "marqdo.environment" or "schema_version" in report:
        fail("the staged environment report is not the current versionless marqdo.environment")
    protocols = report.get("protocols", {})
    expected_protocols = {
        "marqdo.analysis": {"marqdo.analysis.extensions"},
        "marqdo.observation": {"marqdo.observation.extension_events"},
        "marqdo.cli-tool": {"marqdo.tool.requires_capabilities"},
        "marqdo.diagnostic": {"marqdo.diagnostic.guidance"},
    }
    for protocol, required_features in expected_protocols.items():
        entry = protocols.get(protocol)
        if (
            not isinstance(entry, dict)
            or set(entry) != {"features"}
            or not required_features.issubset(set(entry["features"]))
        ):
            fail(
                f"the staged environment report does not provide `{protocol}` "
                f"with {sorted(required_features)} (versionless entry)"
            )
    if report.get("producer", {}).get("version") != version:
        fail("the staged marqdo binary version does not match RELEASE_INFO.json")
    embedded = report.get("producer", {}).get("source", {}).get("sha")
    if embedded != source_sha:
        fail(
            f"the staged marqdo binary embeds source {embedded!r}, not {source_sha}; "
            "rebuild with MARQDO_BUILD_SOURCE_SHA set to the release commit"
        )
    worker = report.get("worker", {})
    if worker.get("status") != "present" or worker.get("source_sha") != source_sha:
        fail(
            "the staged provider worker does not report the release commit; "
            "rebuild it with MARQDO_BUILD_SOURCE_SHA set to the release commit"
        )
    bundle = report.get("bundle", {})
    if stdlib_info is None:
        if bundle.get("status") != "absent":
            fail("the standalone CLI unexpectedly resolved a standard-library Bundle")
        return
    if bundle.get("status") != "verified":
        fail("the staged archive does not contain a verified adjacent stdlib Bundle")
    if bundle.get("tree_digest") != stdlib_info.get("tree_digest"):
        fail("the staged environment report does not match the archived Bundle digest")


def stage(
    stage_dir: Path,
    version: str,
    source_sha: str,
    target: str,
    stdlib_dir: Path | None,
    stdlib_info: dict | None,
) -> dict:
    stage_dir.mkdir(parents=True)
    release_dir = ROOT / "target" / "release"
    suffix = ".exe" if target == "x86_64-pc-windows-msvc" else ""
    binaries = [name + suffix for name in BINARIES]
    for name in binaries:
        binary = release_dir / name
        if not binary.is_file():
            fail(f"missing release binary {binary}; build with --release --locked first")
        installed = stage_dir / name
        shutil.copy2(binary, installed)
        installed.chmod(0o755)

    for name in ("README.md", "CHANGELOG.md", "COMPATIBILITY.md"):
        shutil.copy2(ROOT / name, stage_dir / name)
    shutil.copy2(ROOT / "LICENSE-APACHE", stage_dir / "LICENSE-APACHE")

    copy_tree(ROOT / "spec", stage_dir / "spec")
    copy_tree(ROOT / "docs" / "developers", stage_dir / "docs" / "developers")

    # The bundled stdlib is a required runtime artifact, not a build-machine
    # side effect: copy the verified tree next to the binary (ADR/SPEC H-08).
    if stdlib_dir is not None:
        copy_tree(stdlib_dir, stage_dir / "stdlib")

    # The archive binds product identity to the shipped Bundle before any
    # checksum or RELEASE_INFO.json is written.
    verify_binary_identity(stage_dir / binaries[0], version, source_sha, stdlib_info)

    # Examples without local build output, then the freshly built extension
    # artifacts so a clean install can run every example without a compiler.
    copy_tree(ROOT / "examples", stage_dir / "examples")
    for build_dir in stage_dir.glob("examples/*/build"):
        shutil.rmtree(build_dir, ignore_errors=True)
    if target == "x86_64-unknown-linux-gnu" and stdlib_dir is not None:
        for example in EXAMPLES_WITH_BUILD:
            copy_tree(ROOT / "examples" / example / "build", stage_dir / "examples" / example / "build")

    copy_tree(ROOT / "tests" / "consumers", stage_dir / "tests" / "consumers")

    limitations = ROOT / "docs" / "developers" / "release-limits.md"
    shutil.copy2(limitations, stage_dir / "KNOWN_LIMITATIONS.md")
    if stdlib_dir is None:
        notes_path = stage_dir / "KNOWN_LIMITATIONS.md"
        notes_path.write_text(
            "# Standalone CLI archive\n\nThis archive contains the CLI and Provider Worker. "
            "Programs that use standard-library functionality require a separately installed Bundle.\n\n"
            + notes_path.read_text(encoding="utf-8"), encoding="utf-8")

    commit_time = int(git("show", "-s", "--format=%ct", "HEAD"))
    binary_records = {
        name: {
            "sha256": sha256_file(stage_dir / name),
            "size": (stage_dir / name).stat().st_size,
        }
        for name in binaries
    }
    info = {
        "schema": "marqdo.release-info",
        "schema_version": 1,
        "product": "marqdo-cli",
        "product_version": version,
        "source_sha": source_sha,
        "target_triple": target,
        "build_profile": "release",
        "commit_time_utc": time_utc(commit_time),
        "toolchain": toolchain(),
        "binaries": binary_records,
        "stdlib": stdlib_info,
        "protocols": {
            "analysis": "marqdo.analysis",
            "observation": "marqdo.observation",
            "tool": "marqdo.cli-tool",
            "environment": "marqdo.environment",
            "diagnostic": "marqdo.diagnostic",
        },
        "format_contracts": {
            "plugin_abi": "1.x",
            "foreign_wire": 1,
            "provider_manifest": 2,
            "lock": 4,
            "markdown_profile": "marqdo.md.v1",
        },
        "supported_platforms": [target],
        "known_limitations": "KNOWN_LIMITATIONS.md",
        "notes": [
            "Checksums prove content integrity only; they are not a publisher signature.",
            "The provider worker must stay in the same directory as marqdo.",
            "Run `python3 tools/release/smoke.py --archive <this archive>` before publishing.",
        ],
    }
    (stage_dir / "RELEASE_INFO.json").write_text(
        json.dumps(info, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    (stage_dir / "SOURCE_SHA").write_text(source_sha + "\n", encoding="utf-8")
    return {"info": info, "commit_time": commit_time}


def time_utc(epoch: int) -> str:
    return (
        datetime.fromtimestamp(epoch, timezone.utc)
        .replace(microsecond=0)
        .isoformat()
        .replace("+00:00", "Z")
    )


def make_archive(stage_dir: Path, archive: Path, commit_time: int) -> None:
    entries = sorted(path for path in stage_dir.rglob("*") if path.is_file())
    entries.sort(key=lambda path: str(path.relative_to(stage_dir.parent)))
    with archive.open("wb") as raw:
        with gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0) as compressed:
            with tarfile.open(fileobj=compressed, mode="w", format=tarfile.GNU_FORMAT) as tar:
                for path in entries:
                    arcname = str(path.relative_to(stage_dir.parent))
                    info = tar.gettarinfo(str(path), arcname=arcname)
                    info.uid = 0
                    info.gid = 0
                    info.uname = ""
                    info.gname = ""
                    info.mtime = commit_time
                    # Preserve the executable bit of scripts/artifacts; only
                    # force the two release binaries themselves to 0755.
                    if path.name in BINARIES:
                        info.mode = 0o755
                    else:
                        info.mode = path.stat().st_mode & 0o777
                    with path.open("rb") as handle:
                        tar.addfile(info, handle)


def make_zip(stage_dir: Path, archive: Path, commit_time: int) -> None:
    timestamp = datetime.fromtimestamp(commit_time, timezone.utc).timetuple()[:6]
    with zipfile.ZipFile(archive, "w") as package:
        for path in sorted(stage_dir.rglob("*")):
            if path.is_file():
                entry = zipfile.ZipInfo(path.relative_to(stage_dir.parent).as_posix(), timestamp)
                entry.compress_type = zipfile.ZIP_DEFLATED
                with path.open("rb") as source, package.open(entry, "w") as dest:
                    shutil.copyfileobj(source, dest)


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source-sha", required=True)
    parser.add_argument("--version", required=True)
    profile = parser.add_mutually_exclusive_group(required=True)
    profile.add_argument("--stdlib-dir")
    profile.add_argument("--standalone", action="store_true", help="package CLI and Worker without a Bundle")
    parser.add_argument("--bundle-pin", default=None)
    parser.add_argument("--target", default=None)
    parser.add_argument("--out-dir", default=str(ROOT / "dist"))
    parser.add_argument("--skip-example-build", action="store_true")
    args = parser.parse_args(argv)

    if not args.source_sha or len(args.source_sha) != 40 or any(
        ch not in "0123456789abcdef" for ch in args.source_sha
    ):
        fail("--source-sha must be a full lowercase 40-character commit SHA")
    if args.standalone and args.bundle_pin:
        fail("--bundle-pin requires --stdlib-dir")
    stdlib_dir = Path(args.stdlib_dir) if args.stdlib_dir else None
    stdlib_info = (verify_stdlib(stdlib_dir, Path(args.bundle_pin) if args.bundle_pin else None)
                   if stdlib_dir is not None else None)
    check_clean(args.source_sha)
    version = workspace_version()
    if version != args.version:
        fail(f"workspace version is {version}, not {args.version}")
    host = host_target()
    target = args.target or host
    if target not in TARGET_ARCHIVES or target != host:
        fail(f"release target {target} requires a matching supported native toolchain, got {host}")
    if target == "x86_64-unknown-linux-gnu" and stdlib_dir is not None and not args.skip_example_build:
        build_examples()

    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    stage_dir = out_dir / f"marqdo-{version}-{target}"
    shutil.rmtree(stage_dir, ignore_errors=True)
    staged = stage(stage_dir, version, args.source_sha, target, stdlib_dir, stdlib_info)
    archive = out_dir / f"marqdo-{version}-{target}.{TARGET_ARCHIVES[target]}"
    archive.unlink(missing_ok=True)
    pack = make_zip if TARGET_ARCHIVES[target] == "zip" else make_archive
    pack(stage_dir, archive, staged["commit_time"])
    digest = sha256_file(archive)
    checksum = out_dir / f"{archive.name}.sha256"
    checksum.write_text(f"{digest}  {archive.name}\n", encoding="utf-8")
    print(
        json.dumps(
            {
                "archive": str(archive),
                "sha256": digest,
                "checksum_file": str(checksum),
                "size": archive.stat().st_size,
                "source_sha": args.source_sha,
                "version": version,
                "target": target,
            },
            indent=2,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
