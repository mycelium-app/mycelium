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
lib="$work/opt/mycelium/lib"
rm -f "$lib"/*.desktop
sed -e 's|^Exec=.*|Exec=/opt/mycelium/bin/mycelium|' -e 's|^Icon=.*|Icon=/opt/mycelium/lib/mycelium.png|' "$root/nix/release/$entry" > "$lib/$entry"
chmod 644 "$lib/$entry"
sed -i "s|^xdg-desktop-menu install .*|xdg-desktop-menu install --novendor /opt/mycelium/lib/$entry|" "$work/DEBIAN/postinst"
sed -i "s|^xdg-desktop-menu uninstall .*|xdg-desktop-menu uninstall --novendor /opt/mycelium/lib/$entry|" "$work/DEBIAN/prerm"
dpkg-deb --root-owner-group -b "$work" "$deb" > /dev/null

installed=$(dpkg-deb -c "$deb" | grep -o '[^/]*\.desktop$' || true)
[ "$installed" = "$entry" ] || fail "the package carries '$installed', expected $entry"
dpkg-deb --ctrl-tarfile "$deb" | tar -xO ./postinst | grep -q "install --novendor /opt/mycelium/lib/$entry" || fail "postinst does not install $entry"
dpkg-deb --ctrl-tarfile "$deb" | tar -xO ./prerm | grep -q "uninstall --novendor /opt/mycelium/lib/$entry" || fail "prerm does not uninstall $entry"
echo "desktop entry: $entry"
