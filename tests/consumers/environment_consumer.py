#!/usr/bin/env python3
"""Independent consumer for the offline environment/capability report.

Validates a real `marqdo inspect --environment --json` document against
`spec/schemas/environment.schema.json` and the semantic rules of
`spec/protocol-evolution.md` §7: canonical capability lists, the stable
protocol identities and no version members, no host paths or secrets. Imports
only Python's standard library and `jsonschema`; it never links a Rust crate or
runs a project.

usage: environment_consumer.py REPORT.json
"""
import json
import pathlib
import re
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from validate_protocols import load_schema, require_valid, validator

CAPABILITY_ID = re.compile(r"^[a-z][a-z0-9_-]*(\.[a-z][a-z0-9_-]*)+$")
EXPECTED_PROTOCOLS = (
    "marqdo.analysis",
    "marqdo.observation",
    "marqdo.cli-tool",
    "marqdo.diagnostic",
)
REQUIRED_FEATURES = {
    "marqdo.analysis": {"marqdo.analysis.document_ast", "marqdo.analysis.extensions"},
    "marqdo.observation": {
        "marqdo.observation.lifecycle",
        "marqdo.observation.extension_events",
    },
    "marqdo.diagnostic": {"marqdo.diagnostic.guidance"},
}
SECRET_MARKERS = ("token", "api_key", "secret", "authorization", "password")


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: environment_consumer.py REPORT.json")
    path = pathlib.Path(sys.argv[1])
    report = json.loads(path.read_text(encoding="utf-8"))
    require_valid("environment.schema.json", report, "environment")
    if "schema_version" in report:
        raise SystemExit("environment: retired version member at the report root")
    protocols = report["protocols"]
    for protocol in EXPECTED_PROTOCOLS:
        if protocol not in protocols:
            raise SystemExit(f"environment: missing protocol `{protocol}`")
        entry = protocols[protocol]
        if not isinstance(entry, dict):
            raise SystemExit(f"environment: `{protocol}` is not an object")
        if set(entry) != {"features"}:
            raise SystemExit(
                f"environment: `{protocol}` carries retired version members: {sorted(entry)}"
            )
        features = entry["features"]
        if features != sorted(set(features)):
            raise SystemExit(f"environment: {protocol} features are not canonical")
        missing = REQUIRED_FEATURES.get(protocol, set()) - set(features)
        if missing:
            raise SystemExit(f"environment: {protocol} misses {sorted(missing)}")

    text = json.dumps(report).lower()
    for marker in SECRET_MARKERS:
        if marker in text:
            raise SystemExit(f"environment: report contains secret marker {marker!r}")
    if "/root/" in text or "\\users\\" in text:
        raise SystemExit("environment: report contains an absolute host path")

    counts = " ".join(f"{protocol}={len(protocols[protocol]['features'])}" for protocol in EXPECTED_PROTOCOLS)
    print(f"environment: {counts}")


if __name__ == "__main__":
    main()
