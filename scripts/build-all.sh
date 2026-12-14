#!/usr/bin/env bash
# Локальная кросс-сборка всех целевых платформ.
# Требования:
#   - Rust (rustup) с целевыми таргетами: rustup target add <target>
#   - Docker + cross (для Android/Linux-таргетов): cargo install cross --git https://github.com/cross-rs/cross
#   - Xcode (только для iOS-таргетов, на macOS)
set -euo pipefail

ANDROID_TARGETS=(
  aarch64-linux-android
  armv7-linux-androideabi
  x86_64-linux-android
  i686-linux-android
)
LINUX_TARGETS=(
  x86_64-unknown-linux-gnu
  aarch64-unknown-linux-gnu
  x86_64-unknown-linux-musl
)
IOS_TARGETS=(
  aarch64-apple-ios
  aarch64-apple-ios-sim
  x86_64-apple-ios
)
WINDOWS_TARGETS=(
  x86_64-pc-windows-msvc
)

mkdir -p dist

build_cross() {
  local t="$1"
  echo "==> cross build $t"
  cross build --release --target "$t"
  cp "target/$t/release/tg-ws-mobile" "dist/tg-ws-mobile-$t" 2>/dev/null || \
  cp "target/$t/release/tg-ws-mobile.exe" "dist/tg-ws-mobile-$t.exe"
}

build_native() {
  local t="$1"
  echo "==> native build $t"
  cargo build --release --target "$t"
  cp "target/$t/release/tg-ws-mobile" "dist/tg-ws-mobile-$t" 2>/dev/null || \
  cp "target/$t/release/tg-ws-mobile.exe" "dist/tg-ws-mobile-$t.exe"
}

for t in "${ANDROID_TARGETS[@]}" "${LINUX_TARGETS[@]}"; do build_cross "$t"; done
for t in "${WINDOWS_TARGETS[@]}";    do build_native  "$t"; done

if [[ "$(uname)" == "Darwin" ]]; then
  for t in "${IOS_TARGETS[@]}"; do build_native "$t"; done
else
  echo "SKIP: iOS-таргеты собираются только на macOS с Xcode."
fi

echo "Готово. Артефакты в ./dist"