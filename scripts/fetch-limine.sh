#!/bin/sh
# Downloads the official Limine binaries into build/limine and builds its small
# host tool. The archive is pinned by version and SHA-256.
set -eu

VERSION=12.12.0
SHA256=c79f417dbda8f431c6907f1306da83205fe4200130d7d5011786d290e860ff40
URL="https://github.com/Limine-Bootloader/Limine/releases/download/v$VERSION/limine-binary.tar.gz"

cd "$(dirname "$0")/.."
target=build/limine
if [ "$(cat "$target/.version" 2>/dev/null || true)" = "$VERSION" ]; then
    exit 0
fi

mkdir -p build
archive=build/limine-$VERSION.tar.gz
if ! echo "$SHA256  $archive" | sha256sum --check --status 2>/dev/null; then
    echo "Downloading Limine $VERSION"
    curl --fail --silent --show-error --location --output "$archive" "$URL"
    echo "$SHA256  $archive" | sha256sum --check --quiet
fi

rm -rf "$target"
mkdir -p "$target"
tar -xzf "$archive" -C "$target" --strip-components=1
make -s -C "$target" limine
echo "$VERSION" > "$target/.version"
echo "Limine $VERSION is ready"
