#!/bin/bash
# Rust-Kern bauen, Swift-Anbindung erzeugen, Swift-App bauen und als macos/build/rusampl.app packen
# (ad-hoc signiert). Aufruf: macos/build.sh. Unter Linux endet es nach der Anbindung (für `swift test`).
set -euo pipefail
cd "$(dirname "$0")/.."

export MACOSX_DEPLOYMENT_TARGET=26.0
RUST=(--manifest-path crates/ffi/Cargo.toml --target-dir target/mac --release)
LIB=target/mac/release/librusampl_ffi.dylib
[ "$(uname)" = Darwin ] || LIB=target/mac/release/librusampl_ffi.so

echo "==> Rust-Kern"
cargo build "${RUST[@]}"
echo "==> Swift-Anbindung"
cargo run -q "${RUST[@]}" --bin uniffi-bindgen -- generate --library "$LIB" --language swift --out-dir target/mac/uniffi
mkdir -p macos/Sources/RusamplCore/Generated macos/Sources/rusampl_ffiFFI/include
cp target/mac/uniffi/rusampl_ffi.swift macos/Sources/RusamplCore/Generated/
cp target/mac/uniffi/rusampl_ffiFFI.h macos/Sources/rusampl_ffiFFI/include/
cp target/mac/uniffi/rusampl_ffiFFI.modulemap macos/Sources/rusampl_ffiFFI/include/module.modulemap
[ "$(uname)" = Darwin ] || exit 0

echo "==> Swift-App"
swift build --package-path macos -c release
BIN="$(swift build --package-path macos -c release --show-bin-path)"

APP=macos/build/rusampl.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS"
cp "$BIN/Rusampl" "$APP/Contents/MacOS/"
cp macos/Info.plist "$APP/Contents/"
codesign --force --sign - "$APP" >/dev/null
echo "$APP"
