#!/usr/bin/env bash
set -euo pipefail

deb=$1
root=$(cd "$(dirname "$0")/.." && pwd)
app_id=$(sed -n 's/^private const val AppId = "\(.*\)"$/\1/p' "$root/clients/desktop/src/main/kotlin/mycelium/desktop/DesktopPortal.kt")
entry="$app_id.desktop"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

fail() {
  echo "desktop entry check: $1" >&2
  exit 1
}

[ -n "$app_id" ] || fail "no AppId in DesktopPortal.kt"
[ -f "$root/nix/release/$entry" ] || fail "nix/release has no $entry"
grep -q "share/applications/$entry" "$root/nix/release/desktop.nix" || fail "desktop.nix does not install $entry"

dpkg-deb -R "$deb" "$work"
applications="$work/usr/share/applications"
rm -f "$work"/opt/mycelium/lib/*.desktop
mkdir -p "$applications"
sed -e 's|^Exec=.*|Exec=/opt/mycelium/bin/mycelium|' -e 's|^Icon=.*|Icon=/opt/mycelium/lib/mycelium.png|' "$root/nix/release/$entry" > "$applications/$entry"
chmod 755 "$work/usr" "$work/usr/share" "$applications"
chmod 644 "$applications/$entry"
sed -i '/^xdg-desktop-menu /d' "$work/DEBIAN/postinst" "$work/DEBIAN/prerm"
dpkg-deb --root-owner-group -b "$work" "$deb" > /dev/null

installed=$(dpkg-deb -c "$deb" | grep -o '\./[^ ]*\.desktop$' || true)
[ "$installed" = "./usr/share/applications/$entry" ] || fail "the package carries '$installed', expected ./usr/share/applications/$entry"

for script in postinst prerm; do
  if dpkg-deb --ctrl-tarfile "$deb" | tar -xO "./$script" | grep -q xdg-desktop-menu; then
    fail "$script still runs xdg-desktop-menu"
  fi
done

echo "desktop entry: $entry"
