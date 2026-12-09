#!/usr/bin/env bash
# Tests scripts/release.sh against a scratch git checkout with a small Cargo
# workspace, and its verify against a fake `gh`. No network is touched.
set -Eeuo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
script="${repo_root}/scripts/release.sh"
work="$(mktemp -d "${TMPDIR:-/tmp}/idx-release-test.XXXXXX")"
trap 'rm -rf "$work"' EXIT
checkout="$work/checkout"
failures=0

export CARGO_HOME="$work/cargo-home"
export GIT_CONFIG_GLOBAL="$work/gitconfig"
export GIT_CONFIG_NOSYSTEM=1
git config --global user.name "release test"
git config --global user.email "release-test@example.invalid"
git config --global init.defaultBranch main
git config --global tag.gpgSign false
git config --global commit.gpgSign false

fail() {
  printf 'FAIL: %s\n' "$*" >&2
  failures=$((failures + 1))
}

release() {
  RELEASE_ROOT="$checkout" bash "$script" "$@"
}

in_checkout() {
  git -C "$checkout" "$@"
}

entry() {
  cat >"$checkout/changes/unreleased/$1"
}

crate() {
  local name="$1" dependency="${2:-}"
  mkdir -p "$checkout/crates/$name/src"
  {
    printf '[package]\nname = "%s"\nversion.workspace = true\nedition.workspace = true\n' "$name"
    if [[ -n "$dependency" ]]; then
      printf '\n[dependencies]\nidx-core.workspace = true\n'
    fi
  } >"$checkout/crates/$name/Cargo.toml"
  : >"$checkout/crates/$name/src/lib.rs"
}

package_json() {
  mkdir -p "$(dirname "$checkout/$1")"
  printf '{\n  "name": "%s",\n  "version": "0.4.0",\n  "license": "MIT"\n}\n' "$2" >"$checkout/$1"
}

# A checkout released as v0.4.0, plus one commit with a bug fix entry.
reset() {
  rm -rf "$checkout"
  mkdir -p "$checkout/changes/unreleased" "$checkout/docs" "$checkout/.github/workflows"
  cat >"$checkout/Cargo.toml" <<'EOF'
[workspace]
resolver = "3"
members = ["crates/idx-core", "crates/idx-cli", "crates/idx-mcp"]

[workspace.package]
version = "0.4.0"
edition = "2024"

[workspace.dependencies]
idx-core = { path = "crates/idx-core", version = "=0.4.0" }
EOF
  crate idx-core
  crate idx-cli with-core
  crate idx-mcp with-core
  package_json package.json idx-cli
  package_json npm/idx-mcp/package.json idx-mcp
  cat >"$checkout/CHANGELOG.md" <<'EOF'
# Changelog

## [0.4.0] - 2026-10-19

### Bug Fixes

- An old fix. (#1)
EOF
  cat >"$checkout/README.md" <<'EOF'
Pin it with `--version v0.4.0`.
EOF
  mkdir -p "$checkout/web/src/content/docs/start"
  cat >"$checkout/web/src/content/docs/start/install.mdx" <<'EOF'
Package version `0.4.0` downloads from the `v0.4.0` release.
EOF
  mkdir -p "$checkout/web/scripts"
  cp "$repo_root/web/scripts/gen-changelog.sh" "$checkout/web/scripts/gen-changelog.sh"
  bash "$checkout/web/scripts/gen-changelog.sh" "$checkout/CHANGELOG.md" \
    "$checkout/web/src/content/docs/changelog"
  cp "$repo_root/.github/workflows/release.yml" "$checkout/.github/workflows/release.yml"
  touch "$checkout/changes/unreleased/.gitkeep"
  (cd "$checkout" && cargo generate-lockfile --offline --quiet)
  mkdir -p "$checkout/verify"
  cat >"$checkout/verify/Cargo.lock" <<'EOF'
version = 4

[[package]]
name = "idx-core"
version = "0.4.0"

[[package]]
name = "idx-verify"
version = "0.0.0"
dependencies = [
 "idx-core",
]
EOF
  in_checkout init --quiet
  in_checkout add -A
  in_checkout commit --quiet -m "release: 0.4.0"
  in_checkout tag v0.4.0
  entry fix.md <<'EOF'
### Bug Fixes

- A fix. (#2)
EOF
  in_checkout add -A
  in_checkout commit --quiet -m "fix: a fix"
}

expect_status() {
  local what="$1" pattern="$2" out
  out="$(release status 2>&1)" || true
  grep -qF -- "$pattern" <<<"$out" || fail "status ${what}: wanted '${pattern}', got: ${out}"
}

expect_prepare_refused() {
  local what="$1" version="$2" pattern="$3" err head
  head="$(in_checkout rev-parse HEAD)"
  if err="$(release prepare "$version" 2>&1)"; then
    fail "prepare accepted ${what}"
  elif ! grep -qF -- "$pattern" <<<"$err"; then
    fail "prepare on ${what} said: ${err}"
  fi
  [[ "$(in_checkout rev-parse HEAD)" == "$head" ]] || fail "prepare on ${what} moved HEAD"
  [[ -f "$checkout/changes/unreleased/fix.md" ]] || fail "prepare on ${what} deleted an entry"
}

# --- status ------------------------------------------------------------------

reset
expect_status "version" "version     0.4.0"
expect_status "last tag" "last tag    v0.4.0, 1 commits since"
expect_status "entries" "unreleased  1 entries, 0 with **Breaking:**, 0 with New Features"
expect_status "a fixes-only bump" "suggested   0.4.1 (patch: fixes only)"
expect_status "agreeing versions" "versions    agree"

entry feature.md <<'EOF'
### New Features

- A feature. (#3)
EOF
expect_status "a feature bump" "suggested   0.5.0 (minor: new features)"

entry breaking.md <<'EOF'
### Output Changes

- **Breaking:** field `x` is gone. (#4)
EOF
expect_status "breaking entries" "3 entries, 1 with **Breaking:**, 1 with New Features"
expect_status "a breaking bump" "suggested   0.5.0 (minor: breaking changes before 1.0)"

reset
sed 's/"version": "0.4.0"/"version": "0.3.9"/' "$checkout/package.json" >"$work/package.json"
mv "$work/package.json" "$checkout/package.json"
expect_status "disagreeing versions" "versions    DISAGREE"
expect_status "the disagreeing file" "package.json"
release status >/dev/null 2>&1 && fail "status exited 0 with disagreeing versions"

reset
rm "$checkout/changes/unreleased/fix.md"
expect_status "no entries" "suggested   nothing to release"

# --- prepare refusals ----------------------------------------------------------

reset
expect_prepare_refused "the current version" 0.4.0 "is not newer than the current version 0.4.0"
expect_prepare_refused "an older version" 0.3.9 "is not newer than the current version 0.4.0"
expect_prepare_refused "a version with a leading zero" 0.05.0 "without leading zeros"
expect_prepare_refused "no version" "" "without leading zeros"

printf 'scratch\n' >"$checkout/untracked.txt"
expect_prepare_refused "an untracked file" 0.4.1 "the working tree is not clean"
rm "$checkout/untracked.txt"
printf '\n' >>"$checkout/README.md"
expect_prepare_refused "a modified file" 0.4.1 "the working tree is not clean"
in_checkout checkout --quiet -- README.md

in_checkout tag v0.4.1
expect_prepare_refused "an existing tag" 0.4.1 "tag v0.4.1 already exists"
in_checkout tag -d v0.4.1 >/dev/null

sed 's/"version": "0.4.0"/"version": "0.3.9"/' "$checkout/package.json" >"$work/package.json"
mv "$work/package.json" "$checkout/package.json"
in_checkout commit --quiet -am "drift"
expect_prepare_refused "disagreeing versions" 0.4.1 "the version fields disagree"

# --- prepare -------------------------------------------------------------------

reset
head="$(in_checkout rev-parse HEAD)"
out="$(release prepare 0.5.0 2>&1)" || fail "prepare failed: ${out}"
[[ "$(in_checkout rev-parse HEAD)" == "$head" ]] || fail "prepare committed"
in_checkout rev-parse -q --verify refs/tags/v0.5.0 >/dev/null && fail "prepare tagged"
grep -q '^version = "0.5.0"$' "$checkout/Cargo.toml" || fail "prepare left the workspace version"
grep -qF 'version = "=0.5.0"' "$checkout/Cargo.toml" || fail "prepare left the idx-core pin"
for file in package.json npm/idx-mcp/package.json; do
  grep -qF '"version": "0.5.0",' "$checkout/$file" || fail "prepare left ${file}"
done
for crate_name in idx-core idx-cli idx-mcp; do
  grep -A1 -xF "name = \"${crate_name}\"" "$checkout/Cargo.lock" | grep -qxF 'version = "0.5.0"' ||
    fail "prepare left ${crate_name} in Cargo.lock"
done
grep -A1 -xF 'name = "idx-core"' "$checkout/verify/Cargo.lock" | grep -qxF 'version = "0.5.0"' ||
  fail "prepare left idx-core in verify/Cargo.lock"
grep -qF -- '--version v0.5.0' "$checkout/README.md" || fail "prepare left the README pin"
diff -u - "$checkout/web/src/content/docs/start/install.mdx" <<'EOF' || fail "prepare left a pin in the web install page"
Package version `0.5.0` downloads from the `v0.5.0` release.
EOF
grep -q '^## \[0.5.0\] - ' "$checkout/CHANGELOG.md" || fail "prepare did not fold the changelog"
grep -qF -- '- A fix. (#2)' "$checkout/CHANGELOG.md" || fail "prepare lost the entry's bullet"
bash "$checkout/web/scripts/gen-changelog.sh" "$checkout/CHANGELOG.md" "$checkout/web-changelog-check" ||
  fail "prepare left a web changelog that the generator cannot rebuild"
diff -ru "$checkout/web/src/content/docs/changelog" "$checkout/web-changelog-check" ||
  fail "prepare left the web changelog pages out of date"
grep -q '^## \[0.5.0\](/changelog/0.5.0/)' "$checkout/web/src/content/docs/changelog/index.md" ||
  fail "prepare did not add 0.5.0 to the web changelog index"
[[ -f "$checkout/web/src/content/docs/changelog/0.5.0.md" ]] ||
  fail "prepare did not write the 0.5.0 page"
[[ -f "$checkout/changes/unreleased/fix.md" ]] && fail "prepare left the folded entry"
for line in \
  "  nix flake check -L" \
  '  git commit -am "release: 0.5.0"' \
  "  git tag v0.5.0" \
  "  git push origin main v0.5.0" \
  "  scripts/release.sh verify 0.5.0"; do
  grep -qxF -- "$line" <<<"$out" || fail "prepare did not print '${line}': ${out}"
done
grep -q 'not main' <<<"$out" && fail "prepare on main warned about the branch"
expect_status "after prepare" "versions    agree"
expect_status "after prepare" "Cargo.toml is at 0.5.0 but the last tag is v0.4.0"

reset
in_checkout checkout --quiet -b release/v0.4.1
out="$(release prepare 0.4.1 2>&1)" || fail "prepare on a branch failed: ${out}"
grep -q 'this is branch release/v0.4.1, not main' <<<"$out" || fail "prepare off main did not say so: ${out}"

reset
in_checkout rm --quiet -r web/scripts web/src/content/docs/changelog
in_checkout commit --quiet -m "no web changelog page"
out="$(release prepare 0.5.0 2>&1)" || fail "prepare without web/scripts/gen-changelog.sh failed: ${out}"
[[ -e "$checkout/web/src/content/docs/changelog" ]] &&
  fail "prepare wrote web changelog pages without web/scripts/gen-changelog.sh"

# --- verify ----------------------------------------------------------------------

reset
release prepare 0.5.0 >/dev/null 2>&1 || fail "prepare for verify failed"
bin="$work/bin"
mkdir -p "$bin"
printf '#!%s\n' "$BASH" >"$bin/gh"
cat >>"$bin/gh" <<'FAKE_GH'
set -euo pipefail
[[ "$1 $2" == "release view" ]] || { echo "fake gh: unexpected $*" >&2; exit 2; }
if [[ "$3" == v* ]]; then
  [[ -f "$FAKE_GH_RELEASE" ]] || { echo "release not found" >&2; exit 1; }
  cat "$FAKE_GH_RELEASE"
else
  printf '{"tagName":"%s"}\n' "$FAKE_GH_LATEST"
fi
FAKE_GH
chmod +x "$bin/gh"
export FAKE_GH_RELEASE="$work/release.json" FAKE_GH_LATEST=v0.5.0

notes="$(CHANGELOG_ROOT="$checkout" bash "$repo_root/scripts/changelog.sh" notes 0.5.0)"
all_assets=(
  idx-linux-x64 idx-linux-arm64 idx-darwin-arm64 idx-darwin-x64
  idx-mcp-linux-x64 idx-mcp-linux-arm64 idx-mcp-darwin-arm64 idx-mcp-darwin-x64
  SHA256SUMS install.sh
)

# A release JSON: draft flag, body, then asset names (each 100 bytes).
fake_release() {
  local draft="$1" body="$2"
  shift 2
  jq -n --argjson draft "$draft" --arg body "$body" --args '{
    tagName: "v0.5.0", url: "https://example.invalid/v0.5.0",
    isDraft: $draft, isPrerelease: false, body: $body,
    assets: [$ARGS.positional[] | {name: ., size: 100}]
  }' "$@" >"$FAKE_GH_RELEASE"
}

verify() {
  PATH="$bin:$PATH" release verify "$@"
}

fake_release false "$notes" "${all_assets[@]}"
out="$(verify 0.5.0 2>&1)" || fail "verify refused a complete release: ${out}"
grep -qF "assets      all 10 present" <<<"$out" || fail "verify did not read 10 assets from release.yml: ${out}"
grep -qF "notes       match CHANGELOG.md" <<<"$out" || fail "verify did not match the notes: ${out}"
grep -qF "cargo publish -p idx-core" <<<"$out" || fail "verify did not print the crate publish order"
out="$(verify v0.5.0 2>&1)" || fail "verify refused a v-prefixed version: ${out}"

fake_release false "$(printf '%s' "$notes" | sed 's/$/\r/')" "${all_assets[@]}"
verify 0.5.0 >/dev/null 2>&1 || fail "verify refused notes with CRLF line endings"

fake_release false "$notes" "${all_assets[@]:1}"
if out="$(verify 0.5.0 2>&1)"; then
  fail "verify accepted a missing asset"
elif ! grep -qF "missing asset idx-linux-x64" <<<"$out"; then
  fail "verify on a missing asset said: ${out}"
fi

fake_release false "stale notes" "${all_assets[@]}"
if out="$(verify 0.5.0 2>&1)"; then
  fail "verify accepted notes that differ from CHANGELOG.md"
elif ! grep -qF "release notes differ from CHANGELOG.md" <<<"$out"; then
  fail "verify on stale notes said: ${out}"
fi

fake_release true "$notes" "${all_assets[@]}"
verify 0.5.0 >/dev/null 2>&1 && fail "verify accepted a draft release"

FAKE_GH_LATEST=v0.4.0
fake_release false "$notes" "${all_assets[@]}"
out="$(verify 0.5.0 2>&1)" || fail "verify failed on an older latest release: ${out}"
grep -qF "latest      v0.4.0, not v0.5.0" <<<"$out" || fail "verify did not report latest: ${out}"

rm "$FAKE_GH_RELEASE"
verify 0.5.0 >/dev/null 2>&1 && fail "verify accepted a missing release"
verify 0.5 >/dev/null 2>&1 && fail "verify accepted a malformed version"

yml_assets="$(sed -n 's/^ *asset: \([a-z0-9-]*\)$/\1/p' "$repo_root/.github/workflows/release.yml" | sort | paste -sd ' ')"
js_assets="$(sed -n 's/^ *label: "\([a-z0-9-]*\)",$/\1/p' "$repo_root/scripts/install.js" | sort | paste -sd ' ')"
installer_values() { grep -o ") $1=[a-z0-9]*" "$repo_root/install.sh" | sed 's/.*=//' | sort -u; }
sh_assets="$(while read -r os; do
  while read -r arch; do echo "$os-$arch"; done < <(installer_values arch)
done < <(installer_values os) | sort | paste -sd ' ')"
[[ -n "$yml_assets" && "$yml_assets" == "$js_assets" ]] ||
  fail "release.yml builds [$yml_assets] but scripts/install.js downloads [$js_assets]"
[[ "$yml_assets" == "$sh_assets" ]] ||
  fail "release.yml builds [$yml_assets] but install.sh downloads [$sh_assets]"

if ((failures > 0)); then
  printf '%d release test(s) failed\n' "$failures" >&2
  exit 1
fi
printf 'release tests passed\n'
