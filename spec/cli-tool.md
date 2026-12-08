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
  "name": "demo.viewer",
  "version": "0.3.0",
  "command": "demo-view",
  "entrypoint": "bin/demo-view",
  "requires": {
    "protocols": {
      "marqdo.analysis": {
        "features": ["marqdo.analysis.document_ast", "marqdo.diagnostic.guidance"]
      },
      "marqdo.observation": {
        "features": ["marqdo.observation.lifecycle"]
      }
    }
  }
}
```

The [manifest schema](schemas/cli-tool.schema.json) is authoritative.
`version` identifies the tool package and uses SemVer. There is no protocol
version: `schema: "marqdo.cli-tool"` names the one current Tool contract and
`requires.protocols` declares only the public protocol identities and exact
capabilities the tool actually consumes.

- `requires` may be empty when the tool consumes no protocol capability.
- An empty protocol object (`"marqdo.analysis": {}`) requires the protocol core
  without optional capabilities.
- Feature lists are strictly sorted and unique.
- A declared protocol must be one the CLI reports as requirable, and every
  named feature must be provided. A missing requirement rejects installation
  before dispatch with the real protocol/capability identity and a next step.
- The retired `schema_version`, `requires.api_revision`, per-protocol
  `generation` and exact-integer `analysis`/`observation` members are rejected
  with `tool.manifest_retired_version`; they are never dual-read. Rebuild and
  reinstall such tools.

The CLI validates requirements against its offline capability report
([environment.md](environment.md)). Growth adds named capabilities under the
same `marqdo.cli-tool` identity; it never adds a protocol version or requires
an unrelated tool to change, rebuild or re-release.

## Install and run

Use `marqdo tool install PATH`, `marqdo tool list` and
`marqdo tool remove COMMAND`. Run this sample as `marqdo demo-view ...`.
Commands must match `^[a-z][a-z0-9-]*$` and be available. The entrypoint
must be an executable regular file within the bundle. Symlinks, special
files and root `record.json` are rejected. The CLI verifies and installs
the entire bundle atomically, then checks the installed file set and
SHA-256 digests before execution.

The process inherits standard streams and receives the original arguments and
`MARQDO_BIN`. Tool discovery is explicit through the install directory, which
may be set with `MARQDO_TOOL_HOME`. There is no dispatch revision environment
variable: the Tool contract has a single current identity.
To replace a retired registration, remove its command, rebuild the tool
with this manifest and install the rebuilt bundle.
