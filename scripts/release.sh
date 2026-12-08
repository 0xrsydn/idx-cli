#!/usr/bin/env bash
# Versioned app releases (vX.Y.Z): what is waiting, the release commit, and a
# check of the published GitHub release. It never commits, tags, pushes or
# publishes; it prints those commands for a person to run.
#
#   scripts/release.sh status          # version, last tag, entries, suggested bump
#   scripts/release.sh prepare 0.6.0   # changelog + version bump, then next steps
#   scripts/release.sh verify 0.6.0    # the GitHub release has its assets and notes
#
# RELEASE_ROOT points at another checkout (default: this repository), and
# RELEASE_REPO at another GitHub repository (default: 0xrsydn/idx-cli).
set -Eeuo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="${RELEASE_ROOT:-$(cd "${script_dir}/.." && pwd)}"
repo="${RELEASE_REPO:-0xrsydn/idx-cli}"
version_re='^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$'

# Files that pin the latest release for install instructions (vX.Y.Z or `X.Y.Z`).
doc_pins=(
  "README.md"
  "web/src/content/docs/start/install.mdx"
)

die() {
  printf 'release: %s\n' "$*" >&2
  exit 1
}

usage() {
  sed -n '2,11p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
}

git_root() {
  git -C "$root" "$@"
}

changelog() {
  CHANGELOG_ROOT="$root" bash "${script_dir}/changelog.sh" "$@"
}

# A version as a string that sorts like the version: 0.10.0 after 0.9.9.
version_key() {
  local major minor patch
  IFS=. read -r major minor patch <<<"$1"
  printf '%06d%06d%06d' "$((10#$major))" "$((10#$minor))" "$((10#$patch))"
}

cargo_version() {
  awk '
    /^\[/ { inside = ($0 == "[workspace.package]") }
    inside && /^version *= *"/ { split($0, part, "\""); print part[2]; exit }
  ' "${root}/Cargo.toml"
}

core_pin() {
  awk '
    /^idx-core *= *\{/ && match($0, /version *= *"=[^"]*"/) {
      pin = substr($0, RSTART, RLENGTH); sub(/^version *= *"=/, "", pin); sub(/"$/, "", pin)
      print pin; exit
    }
  ' "${root}/Cargo.toml"
}

package_version() {
  awk '/^  "version": "/ { split($0, part, "\""); print part[4]; exit }' "${root}/$1"
}

lock_version() {
  local file="${2:-Cargo.lock}"
  awk -v want="name = \"$1\"" '
    $0 == want { getline; split($0, part, "\""); print part[2]; exit }
  ' "${root}/${file}"
}

# "<source>\t<version>" for every place the app version lives.
versions() {
  printf 'Cargo.toml\t%s\n' "$(cargo_version)"
  printf 'Cargo.toml idx-core pin\t%s\n' "$(core_pin)"
  printf 'package.json\t%s\n' "$(package_version package.json)"
  printf 'npm/idx-mcp/package.json\t%s\n' "$(package_version npm/idx-mcp/package.json)"
  local crate pin file tick='`'
  for crate in idx-core idx-cli idx-mcp; do
    printf 'Cargo.lock %s\t%s\n' "$crate" "$(lock_version "$crate")"
  done
  if [[ -f "${root}/verify/Cargo.lock" ]]; then
    printf 'verify/Cargo.lock idx-core\t%s\n' "$(lock_version idx-core verify/Cargo.lock)"
  fi
  for file in "${doc_pins[@]}"; do
    [[ -f "${root}/${file}" ]] || continue
    while IFS= read -r pin; do
      printf '%s\t%s\n' "$file" "${pin#v}"
    done < <(grep -oE "v[0-9]+\.[0-9]+\.[0-9]+|${tick}[0-9]+\.[0-9]+\.[0-9]+${tick}" "${root}/${file}" |
      tr -d "$tick" | sort -u)
  done
}

versions_agree() {
  [[ "$(versions | cut -f2 | sort -u | wc -l | tr -d ' ')" == 1 ]] && [[ -n "$(cargo_version)" ]]
}

entry_files() {
  [[ -d "${root}/changes/unreleased" ]] || return 0
  find "${root}/changes/unreleased" -maxdepth 1 -type f -name '*.md' ! -name 'summary.md' | LC_ALL=C sort
}

# Entries holding a line that matches the pattern.
count_entries_with() {
  local pattern="$1" file count=0
  while IFS= read -r file; do
    grep -qE -- "$pattern" "$file" && count=$((count + 1))
  done < <(entry_files)
  printf '%s' "$count"
}

last_tag() {
  git_root describe --tags --abbrev=0 --match 'v[0-9]*' HEAD 2>/dev/null || true
}

cmd_status() {
  [[ -f "${root}/Cargo.toml" ]] || die "no Cargo.toml in ${root}"
  local current tag since entries breaking features
  current="$(cargo_version)"
  tag="$(last_tag)"
  if [[ -n "$tag" ]]; then
    since="$(git_root rev-list --count "${tag}..HEAD")"
  else
    since="$(git_root rev-list --count HEAD)"
  fi
  entries="$(entry_files | wc -l | tr -d ' ')"
  breaking="$(count_entries_with '\*\*Breaking:\*\*')"
  features="$(count_entries_with '^### New Features')"

  printf 'version     %s\n' "${current:-unknown}"
  printf 'last tag    %s, %s commits since\n' "${tag:-none}" "$since"
  if [[ -n "$tag" && "$tag" != "v${current}" ]]; then
    printf '            Cargo.toml is at %s but the last tag is %s: a prepared release not yet tagged?\n' \
      "$current" "$tag"
  fi
  printf 'unreleased  %s entries, %s with **Breaking:**, %s with New Features\n' \
    "$entries" "$breaking" "$features"

  if ((entries == 0)); then
    printf 'suggested   nothing to release\n'
  elif [[ "$current" =~ $version_re ]]; then
    local major="${BASH_REMATCH[1]}" minor="${BASH_REMATCH[2]}" patch="${BASH_REMATCH[3]}"
    if ((major == 0)); then
      if ((breaking > 0)); then
        printf 'suggested   0.%s.0 (minor: breaking changes before 1.0)\n' "$((minor + 1))"
      elif ((features > 0)); then
        printf 'suggested   0.%s.0 (minor: new features)\n' "$((minor + 1))"
      else
        printf 'suggested   0.%s.%s (patch: fixes only)\n' "$minor" "$((patch + 1))"
      fi
    elif ((breaking > 0)); then
      printf 'suggested   %s.0.0 (major: breaking changes)\n' "$((major + 1))"
    elif ((features > 0)); then
      printf 'suggested   %s.%s.0 (minor: new features)\n' "$major" "$((minor + 1))"
    else
      printf 'suggested   %s.%s.%s (patch: fixes only)\n' "$major" "$minor" "$((patch + 1))"
    fi
  fi

  if versions_agree; then
    printf 'versions    agree (Cargo.toml, idx-core pin, both package.json, Cargo.lock, doc pins)\n'
  else
    printf 'versions    DISAGREE:\n'
    versions | awk -F'\t' '{ printf "            %-40s %s\n", $1, ($2 == "" ? "missing" : $2) }'
    exit 1
  fi
}

# Replaces every literal occurrence of one string with another.
replace_literal() {
  local file="$1" old="$2" new="$3"
  awk -v old="$old" -v new="$new" '
    {
      out = ""; rest = $0
      while ((i = index(rest, old)) > 0) { out = out substr(rest, 1, i - 1) new; rest = substr(rest, i + length(old)) }
      print out rest
    }
  ' "$file" >"${file}.release-tmp"
  mv "${file}.release-tmp" "$file"
}

bump_cargo_toml() {
  local old="$1" new="$2" file="${root}/Cargo.toml"
  awk -v old="$old" -v new="$new" '
    /^\[/ { inside = ($0 == "[workspace.package]") }
    inside && $0 == "version = \"" old "\"" { $0 = "version = \"" new "\"" }
    /^idx-core *= *\{/ { sub("version = \"=" old "\"", "version = \"=" new "\"") }
    { print }
  ' "$file" >"${file}.release-tmp"
  mv "${file}.release-tmp" "$file"
}

bump_package_json() {
  local file="${root}/$1" old="$2" new="$3"
  awk -v old="$old" -v new="$new" '
    !done && $0 == "  \"version\": \"" old "\"," { $0 = "  \"version\": \"" new "\","; done = 1 }
    { print }
  ' "$file" >"${file}.release-tmp"
  mv "${file}.release-tmp" "$file"
}

bump_lock_package() {
  local file="${root}/$1" pkg="$2" old="$3" new="$4"
  awk -v pkg="name = \"${pkg}\"" -v old="version = \"${old}\"" -v new="version = \"${new}\"" '
    prev == pkg && $0 == old { $0 = new }
    { print; prev = $0 }
  ' "$file" >"${file}.release-tmp"
  mv "${file}.release-tmp" "$file"
}

cmd_prepare() {
  local version="${1:-}"
  [[ "$version" =~ $version_re ]] || die "prepare takes a version such as 0.6.0, without leading zeros"
  local current
  current="$(cargo_version)"
  [[ -n "$(git_root status --porcelain)" ]] &&
    die "the working tree is not clean; commit or set aside changes first"
  versions_agree || die "the version fields disagree; see scripts/release.sh status"
  [[ "$(version_key "$version")" > "$(version_key "$current")" ]] ||
    die "${version} is not newer than the current version ${current}"
  git_root rev-parse -q --verify "refs/tags/v${version}" >/dev/null &&
    die "tag v${version} already exists"
  command -v cargo >/dev/null || die "cargo is not on PATH; run inside nix develop"

  changelog release "$version"
  trap 'printf "release: prepare stopped part way; undo with: git checkout -- .\n" >&2' ERR

  bump_cargo_toml "$current" "$version"
  bump_package_json package.json "$current" "$version"
  bump_package_json npm/idx-mcp/package.json "$current" "$version"
  local file
  for file in "${doc_pins[@]}"; do
    if [[ -f "${root}/${file}" ]]; then
      replace_literal "${root}/${file}" "v${current}" "v${version}"
      replace_literal "${root}/${file}" "\`${current}\`" "\`${version}\`"
    fi
  done
  if [[ -f "${root}/web/scripts/gen-changelog.sh" ]]; then
    bash "${root}/web/scripts/gen-changelog.sh" "${root}/CHANGELOG.md" \
      >"${root}/web/src/content/docs/changelog.md"
  fi
  (cd "$root" && cargo update --workspace --offline --quiet)
  if [[ -f "${root}/verify/Cargo.lock" ]]; then
    bump_lock_package verify/Cargo.lock idx-core "$current" "$version"
  fi
  trap - ERR

  if ! versions_agree || [[ "$(cargo_version)" != "$version" ]]; then
    versions | awk -F'\t' '{ printf "  %-40s %s\n", $1, $2 }' >&2
    die "the version fields do not all read ${version} after the bump; undo with: git checkout -- ."
  fi

  printf 'release: %s prepared from %s; nothing is committed, tagged or pushed.\n\n' "$version" "$current"
  printf 'Review CHANGELOG.md (scripts/changelog.sh notes %s prints the release notes), then:\n\n' "$version"
  printf '  nix flake check -L\n'
  printf '  git commit -am "release: %s"\n' "$version"
  printf '  git tag v%s\n' "$version"
  printf '  git push origin main v%s\n' "$version"
  printf '\nThe tag starts .github/workflows/release.yml. When it finishes:\n\n'
  printf '  scripts/release.sh verify %s\n' "$version"
  local branch
  branch="$(git_root rev-parse --abbrev-ref HEAD)"
  if [[ "$branch" != "main" ]]; then
    printf '\nNote: this is branch %s, not main; tag the commit that lands on main.\n' "$branch"
  fi
}

# The asset names the release workflow attaches, from its `files: |` list.
expected_assets() {
  awk '
    /^[[:space:]]*files: \|[[:space:]]*$/ { match($0, /^[[:space:]]*/); indent = RLENGTH; inside = 1; next }
    inside {
      match($0, /^[[:space:]]*/)
      if ($0 ~ /[^[:space:]]/ && RLENGTH <= indent) { inside = 0; next }
      if ($0 !~ /[^[:space:]]/) next
      name = $0; gsub(/^[[:space:]]+|[[:space:]]+$/, "", name); sub(/.*\//, "", name)
      print name
    }
  ' "${root}/.github/workflows/release.yml"
}

cmd_verify() {
  local version="${1:-}"
  version="${version#v}"
  [[ "$version" =~ $version_re ]] || die "verify takes a version such as 0.6.0, without leading zeros"
  command -v gh >/dev/null || die "gh is not on PATH"
  command -v jq >/dev/null || die "jq is not on PATH"
  local tag="v${version}" release failed=0 expected
  expected="$(expected_assets)"
  [[ -n "$expected" ]] || die "no asset list found in .github/workflows/release.yml"

  release="$(gh release view "$tag" --repo "$repo" --json tagName,url,isDraft,isPrerelease,body,assets)" ||
    die "no GitHub release ${tag} in ${repo}"
  printf 'release     %s\n' "$(jq -r .url <<<"$release")"

  if [[ "$(jq -r .isDraft <<<"$release")" == "true" ]]; then
    printf 'FAIL        the release is still a draft\n'
    failed=1
  fi
  if [[ "$(jq -r .isPrerelease <<<"$release")" == "true" ]]; then
    printf 'FAIL        the release is marked as a prerelease\n'
    failed=1
  fi

  local name size missing=0
  while IFS= read -r name; do
    size="$(jq -r --arg name "$name" '[.assets[] | select(.name == $name)][0].size // empty' <<<"$release")"
    if [[ -z "$size" ]]; then
      printf 'FAIL        missing asset %s\n' "$name"
      missing=$((missing + 1))
    elif ((size == 0)); then
      printf 'FAIL        empty asset %s\n' "$name"
      missing=$((missing + 1))
    fi
  done <<<"$expected"
  if ((missing == 0)); then
    printf 'assets      all %s present\n' "$(wc -l <<<"$expected" | tr -d ' ')"
  else
    failed=1
  fi

  local notes body
  if notes="$(changelog notes "$version" 2>/dev/null)"; then
    body="$(jq -r .body <<<"$release" | tr -d '\r')"
    if [[ "$body" == "$notes" ]]; then
      printf 'notes       match CHANGELOG.md\n'
    else
      printf 'FAIL        release notes differ from CHANGELOG.md; fix with:\n'
      printf '            gh release edit %s --repo %s --notes-file <(scripts/changelog.sh notes %s)\n' \
        "$tag" "$repo" "$version"
      failed=1
    fi
  else
    printf 'FAIL        %s is not in CHANGELOG.md\n' "$version"
    failed=1
  fi

  local latest
  latest="$(gh release view --repo "$repo" --json tagName | jq -r .tagName)" || latest=""
  if [[ "$latest" == "$tag" ]]; then
    printf 'latest      %s\n' "$tag"
  else
    printf 'latest      %s, not %s\n' "${latest:-unknown}" "$tag"
  fi

  if ((failed)); then
    exit 1
  fi
  printf '\nStill manual, from the tagged commit, each only with approval:\n\n'
  printf '  cargo publish -p idx-core && cargo publish -p idx-cli && cargo publish -p idx-mcp\n'
  printf '  npm publish && (cd npm/idx-mcp && npm publish)\n'
}

case "${1:-}" in
  status) shift; cmd_status "$@" ;;
  prepare) shift; cmd_prepare "$@" ;;
  verify) shift; cmd_verify "$@" ;;
  -h | --help | help) usage ;;
  *) usage >&2; exit 2 ;;
esac
