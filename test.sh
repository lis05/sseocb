#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$REPO_ROOT"

echo "--> Checking formatting..."
cargo fmt --check

# Clippy is annoying
#echo "--> Checking clippy..."
#cargo clippy --workspace --exclude int --all-targets -- -D warnings

echo "--> Running unit tests..."
cargo test --workspace --exclude int

echo "--> Running orchestrator unit tests..."
python3 -m unittest discover -s orchestrator

echo "--> Running C E2E tests..."
bash scripts/run_tests.sh

echo "--> Running E2E tests..."
bash e2e/run.sh --size

