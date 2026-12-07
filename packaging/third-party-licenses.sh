#!/usr/bin/env bash
# Writes the licenses of everything built into paraige and paraige-mcp to the file given as
# argument (THIRD-PARTY-LICENSES.txt, shipped in every package by build.sh).
#
#   packaging/third-party-licenses.sh dist/THIRD-PARTY-LICENSES.txt
#
# cargo-about (about.toml) gathers the license of each crate; compact_licenses.py writes each
# license once, after the crates under it with their copyright notices. Some notices sit
# elsewhere in a crate and are added after it:
#   - the Lucide icons (ISC), bundled by gpui-kit-assets, whose crate license is Apache-2.0;
#   - SQLCipher (BSD-3-Clause, Zetetic) and LibTomCrypt, compiled from sqlcipher-src.
# Prerequisite: cargo install cargo-about --locked --features cli
set -euo pipefail

out=${1:?usage: $0 OUTPUT}
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"

json=$(mktemp)
trap 'rm -f "$json"' EXIT
cargo about generate --workspace --format json -o "$json"
python3 -I packaging/compact_licenses.py "$json" "$out"

# Folder of a crate of the dependency graph.
crate_dir() {
  cargo metadata --format-version 1 --locked 2>/dev/null | python3 -c '
import json, os, sys
for package in json.load(sys.stdin)["packages"]:
    if package["name"] == sys.argv[1]:
        print(os.path.dirname(package["manifest_path"]))
        break
' "$1"
}

extra() { # TITLE FILE
  [ -f "$2" ] || { echo "error: license file not found: $2" >&2; exit 1; }
  {
    printf '\n================================================================================\n'
    printf '%s\n' "$1"
    printf -- '--------------------------------------------------------------------------------\n\n'
    cat "$2"
    printf '\n'
  } >>"$out"
}

{
  printf '\n%s\nOther components\n%s\n' "$(printf '=%.0s' {1..80})" "$(printf -- '-%.0s' {1..80})"
} >>"$out"
assets=$(crate_dir gpui-kit-assets)
extra "Lucide icons (ISC License), bundled by gpui-kit-assets — https://lucide.dev" \
  "$assets/LICENSE-LUCIDE"
sqlcipher=$(crate_dir sqlcipher-src)
extra "SQLCipher (BSD 3-Clause License), compiled from sqlcipher-src — https://www.zetetic.net/sqlcipher/" \
  "$sqlcipher/sqlcipher/LICENSE-sqlcipher"
extra "LibTomCrypt, compiled from sqlcipher-src — https://github.com/libtom/libtomcrypt" \
  "$sqlcipher/sqlcipher/LICENSE-libtomcrypt"
