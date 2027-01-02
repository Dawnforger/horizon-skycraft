#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
VERSION="$(tr -d '[:space:]' < "$ROOT/VERSION")"

echo "==> 1/6 Generating original Horizon Cartographer pixel-art assets & lang"
python3 "$ROOT/tools/build_content.py"

echo "==> 2/6 Running pure-Rust logic, persistence, PNG & scale tests"
cargo test --manifest-path "$ROOT/tests/logic/Cargo.toml"

echo "==> 3/6 Running mod crate unit tests"
(cd "$ROOT/mod" && cargo test)

echo "==> 4/6 Running clippy (-D warnings)"
if (cd "$ROOT/mod" && cargo +1.99.1 clippy -V >/dev/null 2>&1); then
    (cd "$ROOT/mod" && cargo +1.99.1 clippy --all-targets -- -D warnings)
elif (cd "$ROOT/mod" && cargo +1.97.1 clippy -V >/dev/null 2>&1); then
    (cd "$ROOT/mod" && cargo +1.97.1 clippy --all-targets -- -D warnings)
elif (cd "$ROOT/mod" && cargo clippy -V >/dev/null 2>&1); then
    (cd "$ROOT/mod" && cargo clippy --all-targets -- -D warnings)
else
    (cd "$ROOT/mod" && RUSTFLAGS="-D warnings" cargo check --all-targets)
fi

echo "==> 5/6 Building Horizon .hmod package"
(cd "$ROOT/mod" && rm -f Cargo.lock && cargo horizon-mod build)

echo "==> 6/6 Checking built .hmod package"
HMOD="$ROOT/mod/target/horizon-mod/horizon_cartographer.hmod"
cargo horizon-mod check "$HMOD"
mkdir -p "$ROOT/dist"
cp "$HMOD" "$ROOT/dist/horizon_cartographer-${VERSION}.hmod"
echo "OK: built $ROOT/dist/horizon_cartographer-${VERSION}.hmod"
