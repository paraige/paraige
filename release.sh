#!/usr/bin/env bash
# Publishes the packages of dist/ (made by ./build.sh) as a GitHub release, with the GitHub CLI (gh):
#
#   tag vX.Y.Z (version of Cargo.toml), title "Paraige X.Y.Z", the files of dist/ attached;
#   notes: what changed, from packaging/notes/X.Y.Z.md (or --notes FILE), then how to install,
#   from packaging/release-notes.md.
#
# Usage:
#   ./release.sh                  checks, shows what will be published, asks for confirmation
#   ./release.sh --dry-run        checks and shows, publishes nothing
#   ./release.sh --draft          release created as a draft (published later on github.com)
#   ./release.sh --prerelease     marked as a pre-release
#   ./release.sh --notes FILE     what changed, from FILE instead of packaging/notes/X.Y.Z.md
#   ./release.sh --repo OWNER/NAME   another repository (default: paraige/paraige)
#   ./release.sh --yes            no confirmation question
#
# Never replaces an existing release: change the version, or delete the release on github.com first.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")" && pwd)
cd "$ROOT"
DIST="$ROOT/dist"
NOTES_TEMPLATE="$ROOT/packaging/release-notes.md"
NOTES_DIR="$ROOT/packaging/notes"

step() { printf '\n\033[1m==> %s\033[0m\n' "$*"; }
warn() { printf '\033[33mwarning:\033[0m %s\n' "$*" >&2; }
fail() { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }

# ---------------------------------------------------------------------------------------------
# Arguments

repo=paraige/paraige
dry_run=false
draft=false
prerelease=false
assume_yes=false
changes_file=""
while [ $# -gt 0 ]; do
  case "$1" in
    --dry-run) dry_run=true ;;
    --draft) draft=true ;;
    --prerelease) prerelease=true ;;
    --yes) assume_yes=true ;;
    --repo) repo=${2:?--repo needs OWNER/NAME}; shift ;;
    --notes) changes_file=${2:?--notes needs a file}; shift ;;
    -h | --help) sed -n '2,17p' "$0"; exit 0 ;;
    *) fail "unknown argument: $1 (see ./release.sh --help)" ;;
  esac
  shift
done
[ -z "$changes_file" ] || [ -f "$changes_file" ] || fail "$changes_file not found"

# ---------------------------------------------------------------------------------------------
# What is released: version, tag, files

command -v gh >/dev/null || fail "gh not found. brew install gh, then gh auth login"
gh auth status --hostname github.com >/dev/null 2>&1 || fail "gh is not logged in: gh auth login"

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[ -n "$VERSION" ] || fail "version not found in Cargo.toml ([workspace.package])"
TAG="v$VERSION"

# What changed in this version: --notes FILE, or else packaging/notes/X.Y.Z.md.
if [ -z "$changes_file" ] && [ -f "$NOTES_DIR/$VERSION.md" ]; then
  changes_file="$NOTES_DIR/$VERSION.md"
fi

FILES=(
  "Paraige-$VERSION-macos-arm64.dmg"
  "Paraige-$VERSION-linux-x86_64.tar.gz"
  "Paraige-$VERSION-windows-x86_64.zip"
  "SHA256SUMS"
)

step "Paraige $VERSION ($TAG) to github.com/$repo"

if [ -n "$changes_file" ]; then
  echo "what changed: ${changes_file#"$ROOT/"}"
else
  warn "no packaging/notes/$VERSION.md (nor --notes FILE): the release notes will only say how to install"
fi

# The packages of this version are all in dist/ and match SHA256SUMS.
for file in "${FILES[@]}"; do
  [ -f "$DIST/$file" ] || fail "dist/$file is missing: run ./build.sh (all platforms) first"
done
(cd "$DIST" && shasum -a 256 -c --quiet SHA256SUMS) || fail "dist/ does not match dist/SHA256SUMS"
echo "dist/: packages present, checksums OK"

# ---------------------------------------------------------------------------------------------
# The repository: reachable, no release for this tag yet, a commit to put the tag on.

repo_info=$(gh repo view "$repo" --json visibility,isEmpty --jq '"\(.visibility) \(.isEmpty)"') \
  || fail "github.com/$repo not found, or no access with this gh account"
read -r visibility is_empty <<<"$repo_info"
[ "$is_empty" = false ] \
  || fail "github.com/$repo has no commit yet: a release needs one to put the tag on (push the code first)"
if [ "$visibility" != PUBLIC ]; then
  warn "github.com/$repo is $(echo "$visibility" | tr '[:upper:]' '[:lower:]'): only people with access to it can download the release"
fi

if gh release view "$TAG" --repo "$repo" >/dev/null 2>&1; then
  fail "the release $TAG already exists on github.com/$repo: change the version in Cargo.toml, or delete it on github.com"
fi

# When paraige-rs is the git repository pushed to $repo, the tag goes on the local commit, which must be
# clean and already pushed. Otherwise (or if the tag already exists there), GitHub puts it on the
# repository's default branch.
target=""
if [ "$(git rev-parse --show-toplevel 2>/dev/null)" = "$ROOT" ]; then
  [ -z "$(git status --porcelain)" ] || fail "uncommitted changes in paraige-rs: commit them, rebuild, then release"
  target=$(git rev-parse HEAD)
  gh api "repos/$repo/commits/$target" --silent >/dev/null 2>&1 \
    || fail "commit ${target:0:7} is not on github.com/$repo yet: git push first"
  echo "tag $TAG on commit ${target:0:7}"
else
  echo "tag $TAG on the default branch of github.com/$repo"
fi

# ---------------------------------------------------------------------------------------------
# Release notes: what changed (optional), then how to install, from the template.

NOTES=$(mktemp)
trap 'rm -f "$NOTES"' EXIT
{
  if [ -n "$changes_file" ]; then
    cat "$changes_file"
    printf '\n\n'
  fi
  sed "s/{{VERSION}}/$VERSION/g" "$NOTES_TEMPLATE"
} >"$NOTES"

args=(release create "$TAG" --repo "$repo" --title "Paraige $VERSION" --notes-file "$NOTES")
[ -n "$target" ] && args+=(--target "$target")
$draft && args+=(--draft)
$prerelease && args+=(--prerelease)
for file in "${FILES[@]}"; do args+=("$DIST/$file"); done

step "Release notes"
cat "$NOTES"

step "Files"
(cd "$DIST" && ls -lh "${FILES[@]}" | awk '{print $5 "\t" $NF}')

kind="release"
$draft && kind="draft release"
$prerelease && kind="pre-release"
if $dry_run; then
  step "Dry run: nothing published. Would run:"
  printf 'gh'; printf ' %q' "${args[@]}"; printf '\n'
  exit 0
fi

if ! $assume_yes; then
  printf '\nPublish the %s %s on github.com/%s? [y/N] ' "$kind" "$TAG" "$repo"
  read -r answer </dev/tty
  [[ "$answer" =~ ^[yYoO]$ ]] || { echo "Cancelled, nothing published."; exit 1; }
fi

step "Publishing"
gh "${args[@]}"
