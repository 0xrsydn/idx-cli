#!/usr/bin/env bash
# Writes the website's changelog from CHANGELOG.md: an index page and one page
# per release. `nix flake check` fails when the committed pages are out of
# date, and `scripts/release.sh prepare` regenerates them.
#
#   web/scripts/gen-changelog.sh CHANGELOG.md web/src/content/docs/changelog
#
# The index is /changelog/ and each release is /changelog/X.Y.Z/, so anchors and
# links stay stable as releases are added. Breaking bullets move from their
# section to an "Upgrading" block at the top of the release's page.
set -euo pipefail

changelog=${1:?usage: gen-changelog.sh <CHANGELOG.md> <output-dir>}
out=${2:?usage: gen-changelog.sh <CHANGELOG.md> <output-dir>}
repo_url=https://github.com/0xrsydn/idx-cli

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$out"

# Trim leading and trailing blank lines.
trim() {
	awk '
    { lines[++n] = $0 }
    END {
      first = 1; while (first <= n && lines[first] ~ /^[[:space:]]*$/) first++
      last = n; while (last >= first && lines[last] ~ /^[[:space:]]*$/) last--
      for (i = first; i <= last; i++) print lines[i]
    }'
}

# First sentence of a paragraph, cut at a word boundary.
first_sentence() {
	awk '
    { gsub(/[[:space:]]+/, " "); text = text (text == "" ? "" : " ") $0 }
    END {
      if (match(text, /[.!?] /)) text = substr(text, 1, RSTART)
      if (length(text) > 220) {
        text = substr(text, 1, 200); sub(/[[:space:]][^[:space:]]*$/, "", text); text = text " ..."
      }
      print text
    }'
}

# Inline links and PR numbers outside code fences, keeping fences intact.
linkify() {
	awk -v repo="$repo_url" '
    /^```/ { fence = !fence; print; next }
    !fence {
      while (match($0, /\(#[0-9]+\)/)) {
        n = substr($0, RSTART + 2, RLENGTH - 3)
        $0 = substr($0, 1, RSTART - 1) "([#" n "](" repo "/pull/" n "))" substr($0, RSTART + RLENGTH)
      }
      # Repository-relative links point at GitHub.
      while (match($0, /\]\(([^)#\/:][^):]*)\/?\)/)) {
        path = substr($0, RSTART + 2, RLENGTH - 3)
        $0 = substr($0, 1, RSTART - 1) "](" repo "/blob/main/" path ")" substr($0, RSTART + RLENGTH)
      }
    }
    { print }'
}

# The version headings, oldest last, with their dates.
awk '/^## \[[0-9]/ {
  if (match($0, /^## \[([0-9]+\.[0-9]+\.[0-9]+)\] - ([0-9-]+)$/, m)) print m[1] "\t" m[2]
}' "$changelog" >"$work/versions.tsv"
[[ -s "$work/versions.tsv" ]] || { echo "gen-changelog: no version headings in $changelog" >&2; exit 1; }

# Split the release notes into one file per version.
awk -v dir="$work" '
  /^## \[[0-9]+\.[0-9]+\.[0-9]+\] - [0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]$/ {
    if (file != "") close(file)
    version = substr($0, 5, index($0, "]") - 5)
    file = dir "/" version ".md"
    next
  }
  file != "" { print > file }
' "$changelog"

versions=()
while IFS=$'\t' read -r version date; do versions+=("$version"); printf '%s\t%s\n' "$version" "$date" >>"$work/dates.tsv"; done <"$work/versions.tsv"

# The index: a cover, where to subscribe, and one entry per release.
{
	cat <<'EOF'
---
title: Changelog
description: Notable changes to idx, idx-mcp and idx-core in each release, newest first.
editUrl: false
---

Notable changes to `idx` (idx-cli), `idx-mcp` and the `idx-core` library, newest
first. Versions follow [Semantic Versioning](https://semver.org); before 1.0, a
minor version (0.4.0, 0.5.0) adds features and a patch version (0.3.3) fixes
them. Each version's section is also its GitHub release notes.

Every release has its own page, so a link such as `/changelog/0.6.0/` keeps
meaning the same version. The whole history is one printed page; subscribe with
`/changelog.xml`.
EOF
	latest="$(head -1 "$work/versions.tsv" | cut -f1)"
	[[ -n "$latest" ]] && printf '\nMerged but not released yet: [changes since v%s](%s/compare/v%s...main).\n' "$latest" "$repo_url" "$latest"
} >"$out/index.md"

index=0
for version in "${versions[@]}"; do
	index=$((index + 1))
	date="$(awk -F'\t' -v v="$version" '$1 == v { print $2 }' "$work/dates.tsv")"
	block="$work/$version.md"
	previous=""
	if ((index < ${#versions[@]})); then previous="${versions[index]}"; fi

	# Summary: everything between the heading and the first section.
	summary="$(awk '/^### / { exit } { print }' "$block" | trim)"
	# Body: from the first section on, without the trailing compare link and the
	# breaking bullets, which the Upgrading block lists.
	body="$(awk 'body; /^### / { body = 1 }' "$block" | sed -e '/^\*\*Full Changelog\*\*:/d' | trim)"
	breaking="$(printf '%s\n' "$body" | grep -E '^- \*\*Breaking:\*\*' || true)"
	if [[ -n "$breaking" ]]; then
		body="$(printf '%s\n' "$body" | grep -vE '^- \*\*Breaking:\*\*' | cat -s | trim)"
	fi

	short="$(printf '%s\n' "$summary" | first_sentence)"
	[[ -n "$short" ]] || short="See the release notes."

	# Index entry.
	{
		printf '\n## [%s](/changelog/%s/) <span class="rel-date">%s</span>\n\n' "$version" "$version" "$date"
		printf '%s\n' "$short"
		if [[ -n "$breaking" ]]; then
			count="$(printf '%s\n' "$breaking" | grep -c .)"
			printf '\n<span class="rel-badge">%s breaking</span> [Read the notes](/changelog/%s/)\n' "$count" "$version"
		else
			printf '\n[Read the notes](/changelog/%s/)\n' "$version"
		fi
	} >>"$out/index.md"

	# Release page.
	{
		cat <<EOF
---
title: "$version"
description: "$(printf '%s' "$short" | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g')"
released: "$date"
slug: changelog/$version
sidebar:
  hidden: true
tableOfContents: false
editUrl: false
---

EOF
		printf 'Released %s · [GitHub release](%s/releases/tag/v%s)' "$date" "$repo_url" "$version"
		if [[ -n "$previous" ]]; then
			printf ' · [Compare with %s](%s/compare/v%s...v%s)' "$previous" "$repo_url" "$previous" "$version"
		fi
		printf '\n\n'
		printf '%s\n' "$summary" | linkify
		printf '\n'
		if [[ -n "$breaking" ]]; then
			printf '## Upgrading\n\n'
			printf '%s\n' "$breaking" | linkify
			printf '\n'
		fi
		if [[ -n "$body" ]]; then
			printf '%s\n' "$body" | awk '/^### / { print "## " substr($0, 5); next } { print }' | linkify
			printf '\n'
		fi
	} >"$out/$version.md"
done

printf 'gen-changelog: %s releases in %s\n' "${#versions[@]}" "$out" >&2
