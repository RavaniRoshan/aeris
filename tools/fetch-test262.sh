#!/usr/bin/env bash
# Fetch Test262 at the pinned revision into third_party/test262 (not vendored: 236 MB).
set -euo pipefail
REV=2e72a642e5e17e8d8a96387ff7e21a1352ab19e4   # 2026-12-08
cd "$(dirname "$0")/.."
mkdir -p third_party
if [ ! -d third_party/test262/.git ]; then
  git clone --filter=blob:none --no-checkout https://github.com/tc39/test262.git third_party/test262
fi
cd third_party/test262
git fetch --depth 1 origin "$REV" 2>/dev/null || git fetch origin
git checkout -q "$REV"
echo "test262 at $(git rev-parse HEAD)"
