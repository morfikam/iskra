#!/bin/sh
# Собирает пакет для Microsoft Store. Нужен makemsix (github.com/microsoft/msix-packaging). Подписывает пакет сам Store.
set -e
cd "$(dirname "$0")/.."
./check-exe.sh
OUT=${OUT:-/home/claude/out}; TOOL=${MAKEMSIX:-/tmp/msix-packaging/.vs/bin/makemsix}
# Store не принимает версии, которые начинаются с нуля, поэтому первая цифра больше на единицу.
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1 | awk -F. '{print $1+1"."$2"."$3".0"}')
D=$(mktemp -d); mkdir "$D/images"
sed "s/@VERSION@/$V/" store/AppxManifest.xml > "$D/AppxManifest.xml"
cp target/x86_64-pc-windows-gnu/release/iskra.exe "$OUT/iskra/WebView2Loader.dll" "$D/"; cp store/images/*.png "$D/images/"
rm -f "$OUT/qenix-store.msix"; "$TOOL" pack -d "$D" -p "$OUT/qenix-store.msix"; rm -r "$D"
echo "пакет $V"
