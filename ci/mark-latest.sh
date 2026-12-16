#!/usr/bin/env bash
# Usage: ci/mark-latest.sh <owner/repository> <image...>
# Marks the newest published release as latest, on GitHub and on each container image.
set -euo pipefail

repository=$1
shift

newest=$(gh api --paginate "repos/$repository/releases?per_page=100" --jq '.[] | select(.draft or .prerelease | not) | .tag_name' | grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' | sort -V | tail -n1)

for image in "$@"; do
  docker buildx imagetools create --tag "$image:latest" "$image:${newest#v}"
done

gh release edit "$newest" --repo "$repository" --latest
echo "latest is $newest"
