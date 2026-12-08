#!/usr/bin/env python3
"""Cold-install smoke test for a built Marqdo release archive.

Extracts the archive into a fresh temporary directory and exercises the shipped
binaries only (never the development source tree): version/help, check/run/call,
lock/sync for a path dependency, Analysis and Observation consumers, Tool
install/dispatch, native and worker plugin transports, foreign kernel, the
Provider v2 worker (positive, unauthorized and missing-helper fail-closed), and
strict mode when the host genuinely supports it.

Usage:
    python3 tools/release/smoke.py --archive dist/marqdo-3.1.0-beta.1-x86_64-unknown-linux-gnu.tar.gz
"""

from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path


def fail(message: str) -> "NoReturn":
    print(f"smoke: FAIL: {message}", file=sys.stderr)
    raise SystemExit(1)


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def sha256_bytes(*chunks: bytes) -> str:
    digest = hashlib.sha256()
    for chunk in chunks:
        digest.update(chunk)
    return "sha256:" + digest.hexdigest()


def stdlib_tree_digest(root: Path) -> str:
    files = sorted(
        (path.relative_to(root).as_posix(), path)
        for path in root.rglob("*.mq.md")
        if path.is_file()
    )
    return sha256_bytes(
        *(
            chunk
            for relative, path in files
            for chunk in (relative.encode(), b"\0", path.read_bytes(), b"\0")
        )
    )


def stdlib_aliases_digest(manifest: dict) -> str:
    chunks: list[bytes] = []
    aliases = sorted(
        manifest.get("public_aliases", []),
        key=lambda alias: (alias["target_module"], alias["target_function"]),
    )
    for alias in aliases:
        chunks.append(alias["target_module"].encode())
        chunks.append(b"\0")
        chunks.append(alias["target_function"].encode())
        chunks.append(b"\0")
        for name in sorted(alias["public_names"]):
            chunks.append(name.encode())
            chunks.append(b"\0")
    return sha256_bytes(*chunks)


def verify_stdlib_bundle(install: Path, info: dict) -> None:
    bundle = install / "stdlib"
    manifest_path = bundle / "stdlib.json"
    if not manifest_path.is_file():
        fail("release archive is missing stdlib/stdlib.json")
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    recorded = info.get("stdlib") or {}
    for required in ("stdlib.json", "io.mq.md", "io/console.mq.md"):
        if not (bundle / required).is_file():
            fail(f"release archive stdlib is missing {required}")
    tree = stdlib_tree_digest(bundle)
    aliases = stdlib_aliases_digest(manifest)
    if recorded.get("tree_digest") != tree or manifest.get("digest") != tree:
        fail(
            f"stdlib tree digest mismatch: RELEASE_INFO={recorded.get('tree_digest')} "
            f"stdlib.json={manifest.get('digest')} actual={tree}"
        )
    if recorded.get("aliases_digest") != aliases or manifest.get("aliases_digest") != aliases:
        fail(
            f"stdlib alias digest mismatch: RELEASE_INFO={recorded.get('aliases_digest')} "
            f"stdlib.json={manifest.get('aliases_digest')} actual={aliases}"
        )
    if recorded.get("name") != manifest.get("name") or recorded.get("version") != manifest.get("version"):
        fail("RELEASE_INFO.stdlib name/version disagree with stdlib/stdlib.json")
    files = [
        path.relative_to(bundle).as_posix()
        for path in bundle.rglob("*")
        if path.is_file()
    ]
    if recorded.get("file_count") != len(files):
        fail(
            f"RELEASE_INFO.stdlib.file_count={recorded.get('file_count')} "
            f"but archive has {len(files)} files"
        )
    print(
        f"smoke: verified stdlib {recorded.get('version')} "
        f"tree={tree} aliases={aliases} files={len(files)}"
    )


class Runner:
    def __init__(self, root: Path):
        self.root = root
        self.marqdo = root / ("marqdo.exe" if os.name == "nt" else "marqdo")
        self.env = dict(os.environ)
        self.env.pop("MARQDO_MODE", None)
        self.env.pop("MARQDO_STDLIB_DIR", None)
        self.env["MARQDO_TOOL_HOME"] = str(root / "tool-home")

    def run(
        self,
        args: list[str],
        *,
        expect: int = 0,
        contains: str | None = None,
        cwd: Path | None = None,
        env: dict | None = None,
    ) -> subprocess.CompletedProcess:
        command = [str(self.marqdo), *args]
        merged = dict(self.env)
        if env:
            merged.update(env)
        result = subprocess.run(
            command,
            cwd=cwd or self.root,
            env=merged,
            capture_output=True,
            encoding="utf-8",
            timeout=120,
        )
        shown = " ".join(command[1:])
        if result.returncode != expect:
            fail(
                f"`marqdo {shown}` exited {result.returncode}, expected {expect}\n"
                f"stdout:\n{result.stdout}\nstderr:\n{result.stderr}"
            )
        if contains is not None:
            haystack = result.stdout + result.stderr
            if contains not in haystack:
                fail(f"`marqdo {shown}` output does not contain {contains!r}:\n{haystack}")
        return result

    def json(self, args: list[str]) -> dict:
        flags = ["--output", "json"] if args[0] in ("run", "call") else ["--json"]
        result = self.run([*args, *flags])
        try:
            return json.loads(result.stdout)
        except json.JSONDecodeError as error:
            fail(f"`marqdo {' '.join([*args, *flags])}` is not JSON: {error}\n{result.stdout}")


ANALYSIS_VERSION = 4
OBSERVATION_VERSION = 2
CLI_TOOL_VERSION = 2
ENVIRONMENT_VERSION = 2
ANALYSIS_CASES = {
    "simple": ("examples/multi-module/index.mq.md", ()),
    "control": ("examples/control-flow.mq.md", ("--require-transfers",)),
}


def verify_environment_report(
    runner: "Runner", install: Path, version: str, source_sha: str, info: dict
) -> None:
    """The packaged binaries must report their real release identity.

    `inspect --environment` is the offline diagnostic export for feedback
    (marqdo-cli#26 §9.2). This also proves the archive was built from the
    recorded commit and ships the recorded Bundle, not a build-machine tree.
    """
    report = runner.json(["inspect", "--environment"])
    if report.get("schema") != "marqdo.environment" or report.get("schema_version") != ENVIRONMENT_VERSION:
        fail("inspect --environment is not the current marqdo.environment generation")
    protocols = report.get("protocols", {})
    for protocol, generation in (
        ("marqdo.analysis", ANALYSIS_VERSION),
        ("marqdo.observation", OBSERVATION_VERSION),
        ("marqdo.cli-tool", CLI_TOOL_VERSION),
    ):
        entry = protocols.get(protocol)
        if not isinstance(entry, dict) or entry.get("generation") != generation:
            fail(f"inspect --environment does not provide `{protocol}` generation {generation}")
    producer = report.get("producer", {})
    if producer.get("version") != version:
        fail("inspect --environment producer version does not match RELEASE_INFO.json")
    embedded = producer.get("source", {}).get("sha")
    if embedded != source_sha:
        fail(
            f"inspect --environment reports source {embedded!r}, expected {source_sha}; "
            "the archive was not built with MARQDO_BUILD_SOURCE_SHA"
        )
    worker = report.get("worker", {})
    if worker.get("status") != "present" or worker.get("source_sha") != source_sha:
        fail("the adjacent provider worker does not report the release commit")
    bundle = report.get("bundle", {})
    declared = info["stdlib"]
    if declared is None:
        if bundle.get("status") != "absent":
            fail("the standalone archive unexpectedly sees a standard-library Bundle")
        return
    if bundle.get("status") != "verified":
        fail("inspect --environment does not see the adjacent Bundle")
    for field in ("name", "version", "tree_digest"):
        if bundle.get(field) != declared.get(field):
            fail(
                f"inspect --environment bundle.{field} does not match RELEASE_INFO.json "
                f"({bundle.get(field)!r} != {declared.get(field)!r})"
            )
    if report.get("diagnostics"):
        fail(f"a verified installation must not report diagnostics: {report['diagnostics']}")
    text = json.dumps(report)
    if str(install) in text:
        fail("inspect --environment contains an absolute host path")
    lowered = text.lower()
    for forbidden in ("api_key", "password", "private key"):
        if forbidden in lowered:
            fail(f"inspect --environment contains forbidden field {forbidden!r}")


def verify_analysis_metadata(protocols: dict) -> None:
    if protocols.get("analysis") != ANALYSIS_VERSION or "analysis_versions" in protocols:
        fail("RELEASE_INFO.json must identify only the current Analysis generation")
    if protocols.get("observation") != OBSERVATION_VERSION:
        fail("RELEASE_INFO.json must identify the current Observation generation")
    if protocols.get("tool") != CLI_TOOL_VERSION:
        fail("RELEASE_INFO.json must identify the current CLI Tool generation")
    if protocols.get("environment") != ENVIRONMENT_VERSION:
        fail("RELEASE_INFO.json must identify the current environment report generation")


def run_consumer(install: Path, consumer: str, *paths: Path) -> None:
    result = subprocess.run(
        [sys.executable, str(install / "tests" / "consumers" / consumer), *map(str, paths)],
        capture_output=True,
        encoding="utf-8",
    )
    if result.returncode != 0:
        fail(f"{consumer} failed:\n{result.stdout}\n{result.stderr}")


def verify_analysis_protocols(runner: Runner, install: Path, info: dict) -> None:
    protocols = info["protocols"]
    verify_analysis_metadata(protocols)
    for case, (source, options) in ANALYSIS_CASES.items():
        analysis = install / f"analysis-{case}.json"
        snapshot = install / f"observation-{case}.json"
        runner.run(["check", source, "--emit", str(analysis)])
        document = json.loads(analysis.read_text(encoding="utf-8"))
        if document.get("schema") != "marqdo.analysis" or document.get("schema_version") != ANALYSIS_VERSION:
            fail(f"{source} did not produce Analysis revision {ANALYSIS_VERSION}")
        if document.get("producer", {}).get("version") != info["product_version"]:
            fail("Analysis producer.version does not match the released product version")
        runner.run(["run", source, "--observation-file", str(snapshot)])
        run_consumer(install, "analysis_consumer.py", analysis, *options)
        run_consumer(install, "observation_consumer.py", "--snapshot", snapshot, "--analysis", analysis)

        # CI installs jsonschema. The standalone smoke can use stdlib Python.
        if importlib.util.find_spec("jsonschema") is not None:
            run_consumer(
                install, "validate_protocols.py", analysis, snapshot,
                install / "examples" / "tool-unknown-name" / "tool.json",
            )


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", required=True)
    parser.add_argument("--workdir", default=None, help="keep the extracted tree here")
    parser.add_argument("--skip-strict", action="store_true")
    args = parser.parse_args(argv)

    archive = Path(args.archive).resolve()
    if not archive.is_file():
        fail(f"archive not found: {archive}")
    checksum_file = archive.with_name(archive.name + ".sha256")
    if checksum_file.is_file():
        expected = checksum_file.read_text(encoding="utf-8").split()[0]
        actual = sha256_file(archive)
        if expected != actual:
            fail(f"archive sha256 {actual} does not match {checksum_file}: {expected}")

    if args.workdir:
        root = Path(args.workdir).resolve()
        shutil.rmtree(root, ignore_errors=True)
        root.mkdir(parents=True)
    else:
        root = Path(tempfile.mkdtemp(prefix="marqdo smoke "))
    try:
        shutil.unpack_archive(str(archive), str(root))
        entries = [path for path in root.iterdir() if path.is_dir()]
        if len(entries) != 1:
            fail(f"archive must contain exactly one top-level directory, found {entries}")
        install = entries[0]
        info = json.loads((install / "RELEASE_INFO.json").read_text(encoding="utf-8"))
        version = info["product_version"]
        source_sha = info["source_sha"]
        if (install / "SOURCE_SHA").read_text(encoding="utf-8").strip() != source_sha:
            fail("SOURCE_SHA does not match RELEASE_INFO.json")
        suffix = ".exe" if os.name == "nt" else ""
        for binary_name in ("marqdo", "marqdo-provider-worker"):
            name = binary_name + suffix
            binary = install / name
            if not binary.is_file() or not os.access(binary, os.X_OK):
                fail(f"{name} is missing or not executable in the archive")
            recorded = info["binaries"][name]["sha256"]
            if sha256_file(binary) != recorded:
                fail(f"{name} sha256 does not match RELEASE_INFO.json")
        if info["stdlib"] is not None:
            verify_stdlib_bundle(install, info)

        runner = Runner(install)
        print(f"smoke: archive version {version}, source {source_sha}")

        version_out = runner.run(["--version"]).stdout.strip()
        if version_out != f"marqdo {version}":
            fail(f"--version printed {version_out!r}, expected 'marqdo {version}'")
        verify_environment_report(runner, install, version, source_sha, info)
        runner.run(["--help"])
        if info["stdlib"] is None:
            verify_standalone(runner, install, root)
            print("smoke: standalone CLI and Worker PASS")
            return 0
        runner.run(["check", "examples/multi-module/index.mq.md"])
        hello = runner.run(["run", "examples/hello.mq.md"]).stdout
        if "你好" not in hello:
            fail(f"hello example printed {hello!r}")

        # The archive must not fall back to a build-machine source tree: removing
        # the shipped stdlib must fail closed (T-PKG-03).
        hidden = install / "stdlib.hidden"
        (install / "stdlib").rename(hidden)
        try:
            broken = runner.run(["run", "examples/hello.mq.md"], expect=1)
            if broken.returncode == 0:
                fail("run succeeded after deleting the bundled stdlib (forbidden fallback)")
            message = broken.stdout + broken.stderr
            if "stdlib" not in message and "打印" not in message and "symbol.unknown" not in message:
                fail(f"missing-stdlib failure is not explicit: {message!r}")
            print("smoke: bundled stdlib missing -> fail-closed OK")
            # A program that uses only the language must still run.
            language_only = runner.run(
                ["call", "examples/factorial.mq.md", "阶乘", "--arg", "n=5"]
            ).stdout.strip()
            if language_only != "120":
                fail(
                    f"language-only call failed without the bundled stdlib: "
                    f"{language_only!r}"
                )
            print("smoke: language-only program runs without the bundled stdlib")
        finally:
            hidden.rename(install / "stdlib")
        factor = runner.run(
            ["call", "examples/factorial.mq.md", "阶乘", "--arg", "n=5"]
        ).stdout.strip()
        if factor != "120":
            fail(f"factorial call printed {factor!r}, expected 120")

        verify_analysis_protocols(runner, install, info)
        runner.run(["check", "examples/multi-module/index.mq.md", "--refs"])
        # Verify both observation destinations from the same installed run.
        run_help = runner.run(["run", "--help"]).stdout
        if any(flag not in run_help for flag in ("--output", "--observation-file", "--observe-variable")):
            fail("run --help is missing current observation options")
        snapshot = install / "observation.json"
        live = runner.run([
            "run", "tests/consumers/fixtures/observation/basic.mq.md",
            "--output", "jsonl", "--observation-file", str(snapshot),
        ])
        events_path = install / "observation.jsonl"
        events_path.write_text(live.stdout, encoding="utf-8")
        events = [json.loads(line) for line in live.stdout.strip("\n").split("\n")]
        if events != json.loads(snapshot.read_bytes())["events"]:
            fail("live events differ from the same run's snapshot")
        if events[0]["payload"]["producer"]["version"] != version:
            fail("Observation producer version does not match the archive")
        if events[0]["schema_version"] != info["protocols"].get("observation"):
            fail("Observation revision does not match RELEASE_INFO.json")
        run_consumer(install, "observation_consumer.py", events_path)

        # Native extension examples package Linux-specific shared libraries and launchers.
        if info["target_triple"] == "x86_64-unknown-linux-gnu":
            verify_linux_extensions(runner, install)

        # Portable package resolution and pure execution run on every target.
        gcd = runner.run(["call", "examples/math-library-demo.mq.md", "main"]).stdout.strip()
        if gcd != "6":
            fail(f"pure math library printed {gcd!r}, expected 6")
        runner.run(["check", "examples/math-library/index.mq.md"])
        removed = install / "removed-math.mq.md"
        removed.write_text(
            '## @exec main\n\n`return math.eval(ref("#公式"), {})`\n',
            encoding="utf-8",
        )
        runner.run(["check", str(removed)], expect=1, contains="symbol.unknown")

        # pure mode: language execution without project grants.
        runner.run(["run", "examples/hello.mq.md", "--mode", "pure"])

        if not args.skip_strict:
            verify_strict_mode(runner)

        print("smoke: PASS")
        return 0
    finally:
        if not args.workdir:
            shutil.rmtree(root, ignore_errors=True)


def verify_standalone(runner: Runner, install: Path, root: Path) -> None:
    if (install / "stdlib").exists():
        fail("the standalone archive contains a standard-library directory")
    outside = root / "independent workspace"
    outside.mkdir()
    fixture = install / "examples/factorial.mq.md"
    runner.run(["check", str(fixture)], cwd=outside)
    result = runner.run(["call", str(fixture), "阶乘", "--arg", "n=5"], cwd=outside)
    if result.stdout.strip() != "120":
        fail(f"standalone factorial returned {result.stdout!r}, expected 120")
    hello = install / "examples/hello.mq.md"
    failure = runner.run(["run", str(hello)], cwd=outside, expect=1)
    message = failure.stdout + failure.stderr
    if not any(word in message for word in ("stdlib", "打印", "symbol.unknown")):
        fail(f"missing bundle failure is not explicit: {message!r}")


def verify_linux_extensions(runner: Runner, install: Path) -> None:
    # Tool Protocol v1: install and dispatch an independent process.
    runner.run(["tool", "install", "examples/tool-unknown-name/tool.json"])
    listed = runner.run(["tool", "list"]).stdout
    if "benchmark" not in listed:
        fail(f"tool list does not contain benchmark:\n{listed}")
    benchmark = runner.run(["benchmark", "run", "."]).stdout
    if "benchmark tool:" not in benchmark:
        fail(f"tool dispatch output unexpected:\n{benchmark}")

    # Callable plugin ABI v1: native (explicit trust) and worker transports.
    native = runner.run(
        [
            "run",
            "examples/plugin-demo/plugin-call.mq.md",
            "--plugin",
            "examples/plugin-demo/build",
            "--trust-native-plugin",
            "--allow-plugin",
            "demo.solver",
        ]
    ).stdout.strip()
    if native != "42":
        fail(f"native plugin example printed {native!r}, expected 42")
    runner.run(
        ["plugin", "inspect", "examples/plugin-demo/build", "--json"]
    )
    worker_dir = install / "worker-plugin"
    worker_dir.mkdir()
    shutil.copy2(install / "examples/plugin-demo/build/solver.so", worker_dir / "solver.so")
    worker_manifest = (
        install / "examples/plugin-demo/build/plugin.yaml"
    ).read_text(encoding="utf-8").replace("kind: native", "kind: worker")
    (worker_dir / "plugin.yaml").write_text(worker_manifest, encoding="utf-8")
    worker = runner.run(
        [
            "run",
            "examples/plugin-demo/plugin-call.mq.md",
            "--plugin",
            str(worker_dir),
            "--allow-plugin",
            "demo.solver",
        ]
    ).stdout.strip()
    if worker != "42":
        fail(f"worker plugin example printed {worker!r}, expected 42")

    # Foreign kernel: no core change for a new language tag.
    kernel = runner.run(
        [
            "run",
            "examples/kernel-mock/demo.mq.md",
            "--kernel",
            "examples/kernel-mock/kernel.json",
            "--allow-foreign",
        ]
    ).stdout.strip()
    if kernel != "42":
        fail(f"foreign kernel example printed {kernel!r}, expected 42")

    # Resource Provider v2 through the shipped worker helper.
    provider = "examples/provider-demo/build/provider.json"
    provider_run = runner.json(
        [
            "run",
            "examples/provider-demo/demo.mq.md",
            "--provider",
            provider,
            "--allow-provider",
            "demo.sensor",
        ]
    )
    if provider_run["run"]["status"] != "ok":
        fail(f"provider run was not successful: {provider_run}")
    reads = [
        event["payload"]
        for event in provider_run["events"]
        if event["kind"] == "effect" and event["payload"]["operation"] == "resource.read"
    ]
    if not reads or reads[-1]["result_code"] != "ok":
        fail(f"provider read did not succeed: {reads}")
    if provider_run["events"][-1]["payload"]["value"] != {"type": "int", "decimal": "5"}:
        fail("provider demo did not return its five-byte read count")
    runner.run(
        [
            "run",
            "examples/provider-demo/unauthorized.mq.md",
            "--provider",
            provider,
        ],
        expect=1,
        contains="permission.denied",
    )
    worker_binary = install / "marqdo-provider-worker"
    shutil.move(str(worker_binary), str(worker_binary.with_suffix(".hidden")))
    try:
        runner.run(
            [
                "run",
                "examples/provider-demo/demo.mq.md",
                "--provider",
                provider,
                "--allow-provider",
                "demo.sensor",
            ],
            expect=1,
            contains="ext.worker_unavailable",
        )
    finally:
        shutil.move(str(worker_binary.with_suffix(".hidden")), str(worker_binary))

    math_backend = runner.run(
        [
            "run",
            "examples/math-backend/demo.mq.md",
            "--plugin",
            "examples/math-backend/build",
            "--trust-native-plugin",
            "--allow-plugin",
            "math.backend",
        ]
    ).stdout.strip()
    if math_backend != "42":
        fail(f"math ABI backend printed {math_backend!r}, expected 42")
    runner.run(
        [
            "run",
            "examples/math-backend/demo.mq.md",
            "--plugin",
            "examples/math-backend/build",
            "--trust-native-plugin",
        ],
        expect=1,
        contains="permission.denied",
    )


def verify_strict_mode(runner: Runner) -> None:
    platform = runner.json(["inspect", "examples/hello.mq.md", "--platform"])
    strict = platform.get("platform", {}).get("strict", {})
    if strict.get("state") == "available":
        runner.run(["run", "examples/hello.mq.md", "--mode", "strict"])
        print(f"smoke: strict available ({strict.get('mechanism')}) and exercised")
    else:
        refused = runner.run(
            ["run", "examples/hello.mq.md", "--mode", "strict"],
            expect=1,
        )
        if "strict" not in (refused.stdout + refused.stderr):
            fail("unsupported strict mode did not fail closed with a strict diagnostic")
        print(f"smoke: strict unsupported on this host; fail-closed refused: {strict}")


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
