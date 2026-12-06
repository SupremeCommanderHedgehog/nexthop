#!/usr/bin/env bash
# Keep total release-package storage under a budget by deleting the
# installer assets of the oldest releases first.
#
#   BUDGET_MB    total size allowed across all release assets (default 2048)
#   KEEP_LATEST  newest releases that are never trimmed (default 3)
#   DRY_RUN=1    print what would be deleted without deleting
#
# SBOMs (*.spdx.json, *.cdx.json) are small and always kept. Needs `gh`
# authenticated with contents:write; GITHUB_REPOSITORY selects the repo.
set -euo pipefail

BUDGET_MB=${BUDGET_MB:-2048}
KEEP_LATEST=${KEEP_LATEST:-3}
repo=${GITHUB_REPOSITORY:?set GITHUB_REPOSITORY=owner/repo}
budget=$((BUDGET_MB * 1024 * 1024))

# Published releases, newest first: one JSON object per line.
releases=$(gh api --paginate "repos/$repo/releases?per_page=100" \
  --jq '.[] | select(.draft | not) | {tag: .tag_name, created: .created_at,
        assets: [.assets[] | {id, name, size}]}' | jq -sc 'sort_by(.created) | reverse | .[]')

total=$(jq -s '[.[].assets[].size] | add // 0' <<<"$releases")
echo "Release assets: $((total / 1048576)) MB of ${BUDGET_MB} MB budget"

if (( total <= budget )); then
  echo "Under budget; nothing to trim."
  exit 0
fi

# Oldest first, skipping the protected newest releases.
candidates=$(jq -sc --argjson keep "$KEEP_LATEST" '.[$keep:] | reverse | .[]' <<<"$releases")

while IFS= read -r rel && (( total > budget )); do
  [[ -z $rel ]] && continue
  tag=$(jq -r .tag <<<"$rel")
  while IFS=$'\t' read -r id name size; do
    [[ -z $id ]] && continue
    echo "Trimming $tag: $name ($((size / 1048576)) MB)"
    if [[ ${DRY_RUN:-0} != 1 ]]; then
      gh api -X DELETE "repos/$repo/releases/assets/$id" >/dev/null
    fi
    total=$((total - size))
  done < <(jq -r '.assets[] | select(.name | test("\\.(spdx|cdx)\\.json$") | not)
                  | [.id, .name, .size] | @tsv' <<<"$rel")
done <<<"$candidates"

echo "Release assets now: $((total / 1048576)) MB"
if (( total > budget )); then
  echo "::warning::Still over budget after trimming every release except the newest $KEEP_LATEST."
fi
