#!/usr/bin/env python3
"""Validate real Marqdo protocol artifacts against their JSON Schemas.

This is an independent consumer: it imports only Python's standard library and
the `jsonschema` package, never the Rust workspace.
"""
import copy
import json
import pathlib
import sys

from jsonschema import Draft202012Validator

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from analysis_consumer import InvalidAnalysis, validate as validate_analysis

try:
    # jsonschema >= 4.18 resolves the external event schema through
    # `referencing`. The CI image may ship an older jsonschema, so keep the
    # standard resolver fallback: the public consumer must run on both.
    from referencing import Registry, Resource
except ImportError:  # pragma: no cover - exercised by the compatibility shim
    Registry = None
    Resource = None

ROOT = pathlib.Path(__file__).resolve().parents[2]
SCHEMA_DIR = ROOT / "spec" / "schemas"


def load_schema(name):
    path = SCHEMA_DIR / name
    schema = json.loads(path.read_text(encoding="utf-8"))
    Draft202012Validator.check_schema(schema)
    return schema


EVENT_SCHEMA_ID = "https://marqdo.dev/schemas/observation-event.schema.json"
EXTENSION_SCHEMA_ID = "https://marqdo.dev/schemas/extension.schema.json"


def validator(schema):
    event = load_schema("observation-event.schema.json")
    extension = load_schema("extension.schema.json")
    if Registry is not None:
        registry = (
            Registry()
            .with_resource(EVENT_SCHEMA_ID, Resource.from_contents(event))
            .with_resource(EXTENSION_SCHEMA_ID, Resource.from_contents(extension))
        )
        return Draft202012Validator(schema, registry=registry)
    # jsonschema < 4.18 (Debian bookworm's python3-jsonschema).
    from jsonschema import RefResolver

    store = {
        EVENT_SCHEMA_ID: event,
        "observation-event.schema.json": event,
        EXTENSION_SCHEMA_ID: extension,
            "extension.schema.json": extension,
    }
    resolver = RefResolver.from_schema(schema, store=store)
    return Draft202012Validator(schema, resolver=resolver)


def require_valid(schema_name, document, label):
    errors = sorted(validator(load_schema(schema_name)).iter_errors(document), key=str)
    if errors:
        raise SystemExit(f"{label}: schema validation failed: {errors[0].message}")


def require_invalid(schema_name, document, label):
    errors = list(validator(load_schema(schema_name)).iter_errors(document))
    if not errors:
        raise SystemExit(f"{label}: expected schema validation to fail")


def semantic_error(document):
    try:
        validate_analysis(document)
    except InvalidAnalysis as error:
        return str(error)
    return None


CURRENT_PROTOCOLS = {
    "marqdo.analysis",
    "marqdo.observation",
    "marqdo.diagnostic",
}


def tool_semantic_error(tool):
    """Validate Tool requirements the JSON Schema cannot express."""
    requires = tool.get("requires") or {}
    protocols = requires.get("protocols") or {}
    for protocol, requirement in protocols.items():
        if protocol not in CURRENT_PROTOCOLS:
            return f"unknown protocol `{protocol}`"
        if "generation" in requirement:
            return f"retired generation member for `{protocol}`"
        features = requirement.get("features") or []
        if features != sorted(set(features)):
            return f"features for `{protocol}` are not unique and sorted"
    return None


def require_tool_rejected(document, label):
    schema_errors = list(validator(load_schema("cli-tool.schema.json")).iter_errors(document))
    error = tool_semantic_error(document)
    if not schema_errors and error is None:
        raise SystemExit(f"{label}: expected schema or tool validation to fail")


def require_rejected(schema_name, document, label):
    """A mutation must be rejected by the schema or the semantic validator."""
    schema_errors = list(validator(load_schema(schema_name)).iter_errors(document))
    error = semantic_error(document)
    if not schema_errors and error is None:
        raise SystemExit(f"{label}: expected schema or semantic validation to fail")


def strict_loads(text, label):
    """Parse JSON rejecting duplicate object keys instead of last-value-wins."""

    def no_duplicates(pairs):
        result = {}
        for key, value in pairs:
            if key in result:
                raise ValueError(f"{label}: duplicate JSON key {key!r}")
            result[key] = value
        return result

    return json.loads(text, object_pairs_hook=no_duplicates)


def drop(document, path):
    parent = document
    for key in path[:-1]:
        parent = parent[key]
    del parent[path[-1]]


def main():
    if len(sys.argv) != 4:
        raise SystemExit(
            "usage: validate_protocols.py ANALYSIS.json OBSERVATION.json TOOL.json"
        )
    analysis_path, observation_path, tool_path = map(pathlib.Path, sys.argv[1:])
    try:
        analysis = strict_loads(analysis_path.read_text(encoding="utf-8"), "analysis")
        observation = strict_loads(observation_path.read_text(encoding="utf-8"), "observation")
        tool = strict_loads(tool_path.read_text(encoding="utf-8"), "tool")
    except ValueError as error:
        raise SystemExit(str(error))

    analysis_schema = "analysis.schema.json"
    require_valid(analysis_schema, analysis, "analysis")
    error = semantic_error(analysis)
    if error is not None:
        raise SystemExit(f"analysis: semantic validation failed: {error}")
    require_valid("observation-file.schema.json", observation, "observation")
    require_valid("cli-tool.schema.json", tool, "tool")

    # V01: every newly required field is load-bearing. Removing it must be
    # rejected by the current schema or the semantic validator; an old
    # same-revision artifact is not accepted.
    required_paths = [
        ["project", "entry_module_id"],
        ["project", "manifest_digest"],
        ["project", "extensions"],
        ["modules", 0, "source"],
        ["modules", 0, "document"],
        ["modules", 0, "anchors"],
        ["modules", 0, "units", 0, "path"],
        ["modules", 0, "units", 0, "parent_id"],
        ["modules", 0, "units", 0, "mode_origin"],
        ["modules", 0, "units", 0, "mode_source_unit_id"],
        ["modules", 0, "units", 0, "heading_span"],
        ["modules", 0, "units", 0, "span"],
        ["modules", 0, "functions"],
        ["modules", 0, "references"],
        ["modules", 0, "calls"],
        ["modules", 0, "resources"],
    ]
    for path in required_paths:
        bad = copy.deepcopy(analysis)
        drop(bad, path)
        require_rejected(analysis_schema, bad, "analysis missing " + "/".join(map(str, path)))

    # Negative mutations: structure, retired version members and traversal must
    # fail closed. The current contract has no version member at all.
    bad = copy.deepcopy(analysis)
    bad["schema_version"] = 4
    require_invalid(analysis_schema, bad, "analysis retired version member")
    bad = copy.deepcopy(analysis)
    bad["schema_version"] = 3
    require_invalid(analysis_schema, bad, "analysis retired older version member")

    # Extension wrapper positive/negative matrix (issue #161 §10 and #13).
    good = copy.deepcopy(analysis)
    good["extensions"] = {
        "com.example.probe": {"critical": False, "data": {"sample": [1, 2]}}
    }
    require_valid(analysis_schema, good, "analysis unknown non-critical extension")
    error = semantic_error(good)
    if error is not None:
        raise SystemExit(f"analysis: unknown non-critical extension rejected: {error}")

    bad = copy.deepcopy(good)
    bad["extensions"]["com.example.probe"]["critical"] = True
    require_rejected(analysis_schema, bad, "analysis unknown critical extension")

    bad = copy.deepcopy(good)
    bad["extensions"] = {"Not A Capability": {"critical": False, "data": None}}
    require_invalid(analysis_schema, bad, "analysis invalid capability identity")

    bad = copy.deepcopy(good)
    bad["extensions"]["com.example.probe"]["extra"] = 1
    require_invalid(analysis_schema, bad, "analysis extension wrapper extra member")

    bad = copy.deepcopy(good)
    bad["extensions"] = {
        f"com.example.cap-{index}": {"critical": False, "data": index}
        for index in range(65)
    }
    require_rejected(analysis_schema, bad, "analysis too many extensions")

    bad = copy.deepcopy(good)
    bad["extensions"]["com.example.probe"]["data"] = "x" * (256 * 1024 + 1)
    require_rejected(analysis_schema, bad, "analysis oversized extension data")

    bad = copy.deepcopy(good)
    deep = None
    for _ in range(40):
        deep = [deep]
    bad["extensions"]["com.example.probe"]["data"] = deep
    require_rejected(analysis_schema, bad, "analysis over-deep extension data")

    # A duplicate capability identity is rejected while decoding, before any
    # map can silently keep the last value.
    duplicate = json.dumps(analysis)
    duplicate = duplicate[:-1] + (
        ',"extensions":{"marqdo.diagnostic.guidance":{"critical":false,"data":{}},'
        '"marqdo.diagnostic.guidance":{"critical":false,"data":{}}}}'
    )
    try:
        strict_loads(duplicate, "analysis duplicate")
        raise SystemExit("analysis duplicate extension identity was accepted")
    except ValueError:
        pass

    bad = copy.deepcopy(analysis)
    bad.pop("modules", None)
    require_invalid(analysis_schema, bad, "analysis missing modules")

    bad = copy.deepcopy(analysis)
    bad["modules"][0]["resources"] = 3
    require_invalid(analysis_schema, bad, "analysis resources integer")

    # V02/V03: tampered digests and spans must never be accepted.
    bad = copy.deepcopy(analysis)
    bad["modules"][0]["source"] = bad["modules"][0]["source"] + "x"
    require_rejected(analysis_schema, bad, "analysis tampered source")

    bad = copy.deepcopy(analysis)
    bad["modules"][0]["source_digest"] = "0" * 64
    require_rejected(analysis_schema, bad, "analysis tampered source digest")

    bad = copy.deepcopy(analysis)
    bad["modules"][0]["document"]["span"]["end"] = 10**12
    require_rejected(analysis_schema, bad, "analysis out-of-range span")

    bad = copy.deepcopy(analysis)
    bad["modules"].append(copy.deepcopy(bad["modules"][0]))
    require_rejected(analysis_schema, bad, "analysis duplicate module id")

    # V04: heading tree and ownership invariants are semantic.
    units = analysis["modules"][0]["units"]
    if len(units) >= 3:
        bad = copy.deepcopy(analysis)
        bad_units = bad["modules"][0]["units"]
        bad_units[1]["parent_id"] = bad_units[2]["id"]
        bad_units[2]["parent_id"] = bad_units[1]["id"]
        require_rejected(analysis_schema, bad, "analysis parent cycle")
        bad = copy.deepcopy(analysis)
        bad["modules"][0]["units"][1]["mode_source_unit_id"] = "root:missing"
        require_rejected(analysis_schema, bad, "analysis mode source outside ancestors")

    # V05: call, reference and resource targets are semantic.
    module = analysis["modules"][0]
    function_ids = {fn["id"] for module_iter in analysis["modules"] for fn in module_iter["functions"]}
    for call in module["calls"]:
        if call["state"] == "function":
            bad = copy.deepcopy(analysis)
            for candidate in bad["modules"][0]["calls"]:
                if candidate["span"] == call["span"] and candidate["function"] == call["function"]:
                    candidate["target"] = "root:missing::missing"
            require_rejected(analysis_schema, bad, "analysis missing call target")
            break
    references = [ref for module_iter in analysis["modules"] for ref in module_iter["references"]]
    for reference in references:
        if reference["state"] == "resolved" and reference["target_unit"] is not None:
            bad = copy.deepcopy(analysis)
            for module_iter in bad["modules"]:
                for candidate in module_iter["references"]:
                    if (
                        candidate["span"] == reference["span"]
                        and candidate["source"] == reference["source"]
                    ):
                        candidate["target_unit"] = "root:missing#missing"
            require_rejected(analysis_schema, bad, "analysis missing reference unit")
            break
    for resource in module["resources"]:
        bad = copy.deepcopy(analysis)
        bad["modules"][0]["resources"][0]["content_digest"] = "0" * 64
        require_rejected(analysis_schema, bad, "analysis tampered resource digest")
        break

    bad = copy.deepcopy(analysis)
    bad["diagnostics"].append(
        {
            "module": module["id"],
            "relative_path": module["relative_path"],
            "span": None,
            "line": None,
            "column": None,
            "severity": "error",
            "code": "test.injected",
            "message": "injected error",
            "hints": [],
        }
    )
    require_rejected(analysis_schema, bad, "analysis successful output with an error")

    # Extension events: the stable carrier accepts one bounded entry and only
    # after run.started; malformed carriers fail closed.
    extension_event = copy.deepcopy(observation["events"][-1])
    extension_event["kind"] = "extension"
    extension_event["payload"] = {}
    extension_event["extensions"] = {
        "com.example.probe": {"critical": False, "data": {"elapsed_ns": 1}}
    }
    good_observation = copy.deepcopy(observation)
    good_observation["events"].insert(len(good_observation["events"]) - 1, extension_event)
    require_valid("observation-file.schema.json", good_observation, "observation extension event")

    bad = copy.deepcopy(good_observation)
    bad["events"][-2]["extensions"]["com.example.probe"]["critical"] = True
    require_valid("observation-file.schema.json", bad, "observation critical extension shape")
    bad = copy.deepcopy(good_observation)
    bad["events"][-2]["payload"] = {"not": "empty"}
    require_invalid(
        "observation-file.schema.json", bad, "observation extension event non-empty payload"
    )

    bad = copy.deepcopy(observation)
    bad["events"][0]["seq"] = "zero"
    require_invalid("observation-file.schema.json", bad, "observation event sequence type")

    bad = copy.deepcopy(observation)
    bad["events"][0]["schema"] = "marqdo.execution-events"
    require_invalid("observation-file.schema.json", bad, "retired event format")

    bad = copy.deepcopy(observation)
    bad["schema_version"] = 2
    require_invalid("observation-file.schema.json", bad, "retired Observation snapshot version member")

    bad = copy.deepcopy(observation)
    bad["events"][0]["schema_version"] = 2
    require_invalid("observation-file.schema.json", bad, "retired Observation event version member")
    # Tool requirements: stable protocol identity plus canonical capability
    # features. No revision, generation or api_revision member exists.
    good_tool = copy.deepcopy(tool)
    good_tool["requires"] = {
        "protocols": {
            "marqdo.analysis": {
                "features": ["marqdo.analysis.document_ast", "marqdo.diagnostic.guidance"],
            }
        },
    }
    require_valid("cli-tool.schema.json", good_tool, "tool current requirements")

    core_only = copy.deepcopy(tool)
    core_only["requires"] = {"protocols": {"marqdo.analysis": {}}}
    require_valid("cli-tool.schema.json", core_only, "tool core protocol requirement")

    bad = copy.deepcopy(good_tool)
    bad["requires"]["analysis"] = 3
    require_invalid("cli-tool.schema.json", bad, "tool retired integer requirement")

    bad = copy.deepcopy(good_tool)
    bad["requires"]["protocols"]["marqdo.analysis"]["generation"] = 4
    require_tool_rejected(bad, "tool retired generation member")

    bad = copy.deepcopy(good_tool)
    bad["requires"]["api_revision"] = 1
    require_tool_rejected(bad, "tool retired api_revision member")

    bad = copy.deepcopy(good_tool)
    bad["schema_version"] = 2
    require_tool_rejected(bad, "tool retired schema_version member")

    bad = copy.deepcopy(good_tool)
    bad["requires"]["protocols"]["marqdo.unknown"] = {}
    require_tool_rejected(bad, "tool unknown protocol")

    bad = copy.deepcopy(good_tool)
    bad["requires"]["protocols"]["marqdo.analysis"]["features"] = [
        "marqdo.analysis.not_a_real_capability"
    ]
    # The consumer cannot know the CLI's feature list; installation does. The
    # schema still keeps the identity shape closed.
    require_valid("cli-tool.schema.json", bad, "tool unknown capability shape")

    bad = copy.deepcopy(good_tool)
    bad["requires"]["protocols"]["marqdo.analysis"]["features"] = [
        "marqdo.diagnostic.guidance",
        "marqdo.analysis.document_ast",
    ]
    require_tool_rejected(bad, "tool unsorted capability features")
    bad = copy.deepcopy(good_tool)
    bad["requires"]["protocols"]["marqdo.analysis"]["features"] = [
        "marqdo.analysis.document_ast",
        "marqdo.analysis.document_ast",
    ]
    require_invalid("cli-tool.schema.json", bad, "tool duplicate capability features")

    bad = copy.deepcopy(tool)
    bad["requires"]["analysis"] = [3]
    require_invalid("cli-tool.schema.json", bad, "tool version requirement array")

    bad = copy.deepcopy(tool)
    bad["entrypoint"] = "../outside"
    require_invalid("cli-tool.schema.json", bad, "tool traversal entrypoint")

    bad = copy.deepcopy(tool)
    bad["version"] = "not semver"
    require_invalid("cli-tool.schema.json", bad, "tool invalid version")

    # Duplicate keys are rejected at every object depth by the boundary
    # decoder, not only on the extension map itself.
    try:
        strict_loads('{"data":{"a":1,"a":2}}', "nested duplicate")
        raise SystemExit("nested duplicate JSON keys were accepted")
    except ValueError:
        pass

    print(
        "validated analysis/observation/tool artifacts "
        f"({len(analysis['modules'])} modules, {len(observation['events'])} events)"
    )


if __name__ == "__main__":
    main()
