#!/usr/bin/env bash
# The same tests here, with the plugins of target/release and the Ferret next to this one.
#
#   e2e/local.sh [plugin…]
set -euo pipefail
cd "$(dirname "$0")/.."
ferret=$(cd "${FERRET:-../ferret}" && pwd)
rm -rf target/e2e-packages
scripts/package.sh linux-x86_64 target/e2e-packages
# With that Ferret in place of the published one.
rm -rf target/e2e-src
mkdir -p target/e2e-src
cp -r e2e/src target/e2e-src/
sed -E "s|^ferret-plugins = .*|ferret-plugins = { path = \"$ferret/crates/ferret-plugins\" }|" e2e/Cargo.toml >target/e2e-src/Cargo.toml
cargo build --manifest-path target/e2e-src/Cargo.toml --target-dir target/e2e
# The real LocalSend is tried too when it is there: see .github/workflows/e2e.yml.
if [ -n "${LOCALSEND_CLI:-}" ]; then
    cp "$LOCALSEND_CLI" target/e2e/debug/localsend-cli
fi
exec target/e2e/debug/e2e target/e2e-packages e2e/fixtures "$@"
