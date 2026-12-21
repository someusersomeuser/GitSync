#!/usr/bin/env bash
set -euo pipefail

: "${ANDROID_NDK_HOME:?ANDROID_NDK_HOME is not set}"
NDK_BIN="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin"

test -x "$NDK_BIN/llvm-ranlib"
test -x "$NDK_BIN/llvm-ar"
ln -sf "$NDK_BIN/llvm-ranlib" "$NDK_BIN/aarch64-linux-android-ranlib"
ln -sf "$NDK_BIN/llvm-ar" "$NDK_BIN/aarch64-linux-android-ar"
echo "$NDK_BIN" >> "$GITHUB_PATH"

"$NDK_BIN/llvm-ranlib" --version
"$NDK_BIN/llvm-ar" --version
