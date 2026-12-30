#!/usr/bin/env bash
# Run the same checks before creating either a CI APK or a release candidate.
set -euo pipefail
bash scripts/check-android-runtime.sh
npm ci
npm run verify -- --fe-only
npm run fmt:rust
node scripts/run-cargo.mjs clippy --workspace --all-targets --target aarch64-linux-android --locked -- -D warnings
node scripts/run-cargo.mjs test -p reader-core -p reed-sources --locked
