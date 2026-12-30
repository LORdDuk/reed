#!/usr/bin/env bash
# Linux CI. Reed targets 37, while Tauri's own Android module still compiles against 36.
set -euo pipefail
sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-/usr/local/lib/android/sdk}}"
manager="$sdk/cmdline-tools/latest/bin/sdkmanager"
if [[ ! -x "$manager" ]]; then
  manager="$(find "$sdk/cmdline-tools" -name sdkmanager -type f | sort -V | tail -n 1)"
fi
[[ -x "$manager" ]] || { echo "Android sdkmanager not found" >&2; exit 1; }
# yes exits on SIGPIPE as soon as sdkmanager has accepted the last license.
set +o pipefail
yes | "$manager" --licenses > /dev/null
set -o pipefail
"$manager" "ndk;27.2.12479018" "platforms;android-36" "platforms;android-37.0" "build-tools;36.0.0" "build-tools;37.0.0" > /dev/null
ndk="$sdk/ndk/27.2.12479018"
bin="$ndk/toolchains/llvm/prebuilt/linux-x86_64/bin"
test -x "$bin/aarch64-linux-android24-clang"
test -x "$bin/llvm-ar"
build_tools="$sdk/build-tools/37.0.0"
for tool in zipalign apksigner dexdump; do
  test -x "$build_tools/$tool"
done
test -r "$build_tools/lib/apksigner.jar"
if [[ -e "$build_tools/aapt2" ]]; then
  test -x "$build_tools/aapt2"
else
  test -x "$build_tools/aapt"
fi
{
  echo "ANDROID_HOME=$sdk"
  echo "ANDROID_SDK_ROOT=$sdk"
  echo "NDK_HOME=$ndk"
  echo "ANDROID_NDK_HOME=$ndk"
  echo "ANDROID_NDK_ROOT=$ndk"
  echo "BUILD_TOOLS=$sdk/build-tools/37.0.0"
  echo "CC_aarch64_linux_android=$bin/aarch64-linux-android24-clang"
  echo "AR_aarch64_linux_android=$bin/llvm-ar"
} >> "$GITHUB_ENV"
