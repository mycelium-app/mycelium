#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0
mkdir "$work/bin"

cat >"$work/bin/gh" <<'EOF'
#!/usr/bin/env bash
case "$1 $2" in
  "api --paginate") jq -r "$5" "$STATE/releases.json" ;;
  "release edit") echo "$3" >"$STATE/latest-release" ;;
esac
EOF
cat >"$work/bin/docker" <<'EOF'
#!/usr/bin/env bash
echo "$6" >"$STATE/${5//[\/:]/_}"
EOF
chmod +x "$work/bin/gh" "$work/bin/docker"

published() {
  for tag in "$@"; do
    printf '{"tag_name":"%s","draft":false,"prerelease":false}\n' "$tag"
  done
}

left_as_draft() {
  printf '{"tag_name":"%s","draft":true,"prerelease":false}\n' "$1"
}

mark() {
  jq -s . >"$work/releases.json"
  STATE="$work" PATH="$work/bin:$PATH" "$root/ci/mark-latest.sh" example/app ghcr.io/example/app >/dev/null
}

expect_latest() {
  name=$1
  tag=$2
  if [ "$(cat "$work/latest-release")" = "$tag" ] && [ "$(cat "$work/ghcr.io_example_app_latest")" = "ghcr.io/example/app:${tag#v}" ]; then
    echo "ok   $name"
  else
    echo "FAIL $name: $(cat "$work/latest-release" "$work/ghcr.io_example_app_latest" | tr '\n' ' ')"
    failures=$((failures + 1))
  fi
}

published v1.2.9 | mark
published v1.2.10 v1.2.9 | mark
expect_latest "releases that finish in order leave the newer one latest" v1.2.10

published v1.2.10 | mark
published v1.2.9 v1.2.10 | mark
expect_latest "an older release that finishes late does not replace the newer one" v1.2.10

{ left_as_draft v1.2.11; published v1.2.10 v1.2.9; } | mark
expect_latest "a newer release that failed before publishing is not latest" v1.2.10

[ "$failures" -eq 0 ]
