#!/usr/bin/env bash
# Combination lane: CLI + a verified external stdlib Bundle.
#
# The independent CLI pipeline runs `cargo test --workspace` with no Marqdo
# ecosystem artifact. Cases that exercise the stdlib surface (print aliases,
# console resources, examples that print, the product Bundle contract) are
# guarded and skip there. This lane enables them against an explicit, verified
# Bundle; it is the consumer of docs/ci.md "combination lane".
set -euo pipefail
: "${MARQDO_TEST_STDLIB_BUNDLE:?set MARQDO_TEST_STDLIB_BUNDLE to a verified Bundle directory}"
export MARQDO_TEST_STDLIB_BUNDLE
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
cargo test --workspace --locked
cargo test -p marqdo-cli --features stdlib-tests --locked \
  --test stdlib_product --test stdlib_alias_routing --test stdlib_bundle \
  --test conformance_semantics
