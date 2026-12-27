#!/bin/sh
# Builds the page of `bashrs showcase` into rash/assets/showcase (`make showcase-bundle`).
# Needs jq, yq, wasm-opt, the wasm32-unknown-unknown target, and the wasm-bindgen
# command of the version in Cargo.lock (or its path in WASM_BINDGEN). Binaryen 125 works, 108
# breaks the page: the last step finds that.
set -eu
cd "$(dirname "$0")/.."
bindgen=${WASM_BINDGEN:-wasm-bindgen}
wanted=$(sed -n '/^name = "wasm-bindgen"$/{n;s/version = "\(.*\)"/\1/p;}' Cargo.lock)
if [ "$("$bindgen" --version)" != "wasm-bindgen $wanted" ]; then
    echo "needs: cargo install wasm-bindgen-cli --version $wanted --locked" >&2
    exit 1
fi
out=$(mktemp -d)
trap 'rm -rf "${out:?}"' EXIT
sh bashrs-showcase/examples.sh rash/src/corpus
CARGO_PROFILE_RELEASE_OPT_LEVEL=s cargo build -p bashrs-showcase --lib --release \
    --target wasm32-unknown-unknown
"$bindgen" --target web --no-typescript --out-dir "$out" \
    "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release/bashrs_showcase.wasm"
# Only the features Rust itself uses: with --all-features wasm-opt writes a module that no
# browser compiles ("expected type externref, found ref.null of type exnref").
wasm-opt -Os --enable-bulk-memory --enable-multivalue \
    --enable-mutable-globals --enable-nontrapping-float-to-int --enable-reference-types \
    --enable-sign-ext -o "$out/small.wasm" "$out/bashrs_showcase_bg.wasm"
mv "$out/small.wasm" "$out/bashrs_showcase_bg.wasm"
cp bashrs-showcase/boot.js "$out/boot.js"
cargo run -q -p bashrs-showcase --bin bashrs-showcase-page > "$out/index.html"
mkdir -p rash/assets/showcase
for file in index.html boot.js bashrs_showcase.js bashrs_showcase_bg.wasm; do
    gzip -9 -n -c "$out/$file" > "rash/assets/showcase/$file.gz"
done
ls -l rash/assets/showcase
cargo test -q -p bashrs --lib test_1361_the_table_for_javascript_values
