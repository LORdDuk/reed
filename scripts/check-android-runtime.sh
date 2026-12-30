#!/usr/bin/env bash
# These classes use only Kotlin/JVM. Run them without generating an Android project.
set -euo pipefail
cd "$(dirname "$0")/.."
src=crates/tauri-plugin-reed-android/android/src/main/java/io/github/lordduk/reed/android
jar=target/android-runtime-tests.jar
mkdir -p target
tests=(tests/android/*Test.kt)
kotlinc "$src"/{ReaderPluginBinding,PickerResult,ReaderRequests,OfflineVoices,SpeechQueue,SpeechPlayback}.kt \
  "${tests[@]}" -include-runtime -d "$jar"
for file in "${tests[@]}"; do
  name=${file##*/}
  java -cp "$jar" "io.github.lordduk.reed.android.${name%.kt}Kt"
done
