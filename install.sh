#!/bin/sh
# Installs the latest ratype release binary on Linux, macOS or Git Bash on Windows.
set -eu

base="${RATYPE_BASE_URL:-https://github.com/Nitant2727/Ratype/releases/latest/download}"
dir="${RATYPE_INSTALL_DIR:-$HOME/.local/bin}"

os=$(uname -s)
arch=$(uname -m)
case "$arch" in
    x86_64 | amd64) cpu=x86_64 ;;
    aarch64 | arm64) cpu=aarch64 ;;
    *) cpu= ;;
esac
bin=ratype
case "$os" in
    Linux) asset="ratype-$cpu-unknown-linux-musl.tar.gz" ;;
    Darwin) asset="ratype-$cpu-apple-darwin.tar.gz" ;;
    MINGW* | MSYS* | CYGWIN*)
        [ "$cpu" = x86_64 ] || cpu=
        asset=ratype-x86_64-pc-windows-msvc.zip
        bin=ratype.exe
        ;;
    *) cpu= ;;
esac
if [ -z "$cpu" ]; then
    echo "ratype: no prebuilt binary for $os $arch; build from source with cargo" >&2
    exit 1
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

curl -fsSL "$base/$asset" -o "$tmp/$asset"
curl -fsSL "$base/$asset.sha256" -o "$tmp/$asset.sha256"

if command -v sha256sum >/dev/null 2>&1; then
    actual=$(sha256sum "$tmp/$asset" | cut -d ' ' -f 1)
else
    actual=$(shasum -a 256 "$tmp/$asset" | cut -d ' ' -f 1)
fi
expected=$(cut -d ' ' -f 1 < "$tmp/$asset.sha256")
if [ "$actual" != "$expected" ]; then
    echo "ratype: checksum mismatch for $asset, nothing installed" >&2
    exit 1
fi

case "$asset" in
    *.zip) unzip -q "$tmp/$asset" -d "$tmp" ;;
    *) tar -xzf "$tmp/$asset" -C "$tmp" ;;
esac
mkdir -p "$dir"
dir=$(cd "$dir" && pwd)
cp "$tmp/$bin" "$dir/$bin"
chmod +x "$dir/$bin"

echo "installed $("$dir/$bin" --version) to $dir/$bin"
case ":$PATH:" in
    *":$dir:"*) ;;
    *) echo "$dir is not on your PATH; add it with: export PATH=\"$dir:\$PATH\"" ;;
esac
