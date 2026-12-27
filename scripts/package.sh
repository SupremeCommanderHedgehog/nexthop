#!/usr/bin/env bash
# Build a release zip and check that the program in it runs.
#
#   scripts/package.sh <name> <target>...
#
# Writes target/package/nexthop-<name>.zip. With more than one target
# (macOS), the programs are joined into one universal binary.
set -euo pipefail

name=nexthop-${1:?name}
shift
cd "$(dirname "$0")/.."
out=target/package
rm -rf "${out:?}/$name" "$out/$name.zip" "$out/check"
mkdir -p "$out/$name" "$out/check"

exe=nexthop
[[ $1 == *windows* ]] && exe=nexthop.exe
built=()
for target in "$@"; do
  cargo build --locked --release --target "$target"
  built+=("target/$target/release/$exe")
done
if (( ${#built[@]} > 1 )); then
  lipo -create -output "$out/$name/$exe" "${built[@]}"
else
  cp "${built[0]}" "$out/$name/$exe"
fi
cp LICENSE.md MANUAL.md config.example.toml "$out/$name/"

cd "$out"
if command -v zip >/dev/null; then
  zip -qr "$name.zip" "$name"
else
  7z a -bso0 "$name.zip" "$name"
fi
unzip -q "$name.zip" -d check
"check/$name/$exe" --version
unzip -l "$name.zip"
