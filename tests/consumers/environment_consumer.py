#!/usr/bin/env python3
"""Independent consumer for the offline environment/capability report.

Validates a real `marqdo inspect --environment --json` document against
`spec/schemas/environment.schema.json` and the semantic rules of
`spec/protocol-evolution.md` §7: canonical capability lists, the current core
generations, no host paths or secrets. Imports only Python's standard library
and `jsonschema`; it never links a Rust crate or runs a project.

usage: environment_consumer.py REPORT.json
"""
import json
import pathlib
import re
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from validate_protocols import load_schema, require_valid, validator

CAPABILITY_ID = re.compile(r"^[a-z][a-z0-9_-]*(\.[a-z][a-z0-9_-]*)+$")
EXPECTED_GENERATIONS = {
    "marqdo.analysis": 4,
    "marqdo.observation": 2,
    "marqdo.cli-tool": 2,
    "marqdo.diagnostic": 1,
}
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
    protocols = report["protocols"]
    current = {
        protocol: requirement.get("generation")
        for protocol, requirement in protocols.items()
        if isinstance(requirement, dict) and "generation" in requirement
    }
    for protocol, generation in EXPECTED_GENERATIONS.items():
        if current.get(protocol) != generation:
            raise SystemExit(
                f"environment: {protocol} generation {current.get(protocol)} "
                f"!= required {generation}"
            )
        features = protocols[protocol]["features"]
        if features != sorted(set(features)):
            raise SystemExit(f"environment: {protocol} features are not canonical")
        missing = REQUIRED_FEATURES.get(protocol, set()) - set(features)
        if missing:
            raise SystemExit(f"environment: {protocol} misses {sorted(missing)}")

    cli_tool = protocols["marqdo.cli-tool"]
    if cli_tool.get("api_revision") != 1:
        raise SystemExit("environment: unexpected Tool api_revision")

    text = json.dumps(report).lower()
    for marker in SECRET_MARKERS:
        if marker in text:
            raise SystemExit(f"environment: report contains secret marker {marker!r}")
    if "/root/" in text or "\\users\\" in text:
        raise SystemExit("environment: report contains an absolute host path")

    print(
        "environment: "
        f"analysis={current['marqdo.analysis']} "
        f"observation={current['marqdo.observation']} "
        f"cli-tool={current['marqdo.cli-tool']} "
        f"diagnostic={current['marqdo.diagnostic']}"
    )


if __name__ == "__main__":
    main()
