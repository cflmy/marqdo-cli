# Marqdo CLI Tool

A CLI Tool is an independent executable registered as a Marqdo subcommand.
It uses public CLI commands and runs with the invoking user's OS permissions.
Plugin trust, Provider grants, Foreign grants and the language sandbox apply
only at their own boundaries.

## Manifest

Put `tool.json` alongside the package's executable and support files.

```json
{
  "schema": "marqdo.cli-tool",
  "schema_version": 2,
  "name": "demo.viewer",
  "version": "0.3.0",
  "command": "demo-view",
  "entrypoint": "bin/demo-view",
  "requires": {
    "api_revision": 1,
    "protocols": {
      "marqdo.analysis": {
        "generation": 4,
        "features": ["marqdo.analysis.document_ast", "marqdo.diagnostic.guidance"]
      },
      "marqdo.observation": {
        "generation": 2,
        "features": ["marqdo.observation.lifecycle"]
      }
    }
  }
}
```

The [manifest schema](schemas/cli-tool.schema.json) is authoritative.
`version` identifies the tool package and uses SemVer. `api_revision` is
required and names the dispatch contract generation. `requires.protocols` is
optional and declares only the public protocols the tool actually consumes:
each entry names the current `generation` and the independently consumable
`features` it requires. Feature lists are strictly sorted and unique.

The CLI validates requirements against its offline capability report
([environment.md](environment.md)): a declared protocol must be one the CLI
reports as requirable, its generation must equal the current generation, and
every named feature must be provided. A missing requirement rejects
installation before dispatch with the real protocol/capability identity and an
upgrade path. A tool that uses only the baseline core may omit `protocols`
entirely. The retired exact-integer `analysis`/`observation` members are not
read; rebuild and reinstall such tools.

The Tool Protocol generation is 2. The generation switch is the one-time
change from
[ADR-0075](../docs/adr/0075-protocol-evolution-stable-core-open-extensions.md);
adding a capability feature does not change it.

## Install and run

Use `marqdo tool install PATH`, `marqdo tool list` and
`marqdo tool remove COMMAND`. Run this sample as `marqdo demo-view ...`.
Commands must match `^[a-z][a-z0-9-]*$` and be available. The entrypoint
must be an executable regular file within the bundle. Symlinks, special
files and root `record.json` are rejected. The CLI verifies and installs
the entire bundle atomically, then checks the installed file set and
SHA-256 digests before execution.

The process inherits standard streams and receives the original arguments,
`MARQDO_BIN` and `MARQDO_API_REVISION`. Tool discovery is explicit through
the install directory, which may be set with `MARQDO_TOOL_HOME`.
To replace a retired registration, remove its command, rebuild the tool
with this manifest and install the rebuilt bundle.
