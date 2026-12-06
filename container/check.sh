#!/bin/sh
# Build a minimal Rust component, confirm it has no imports,
# transpile it with jco-transpile and call it from Deno.
set -eu

rustc --version
cargo --version
wasm-tools --version
deno --version | head -n 1

dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
cd "$dir"
mkdir wit src

cat > wit/world.wit <<'EOF'
package smoke:check;

world smoke {
    export add: func(a: u32, b: u32) -> u32;
}
EOF

cat > Cargo.toml <<'EOF'
[package]
name = "smoke"
version = "0.0.0"
edition = "2024"

[lib]
crate-type = ["cdylib"]

[dependencies]
wit-bindgen = "=0.64.0"
EOF

cat > src/lib.rs <<'EOF'
wit_bindgen::generate!({ world: "smoke", path: "wit" });

struct Smoke;

impl Guest for Smoke {
    fn add(a: u32, b: u32) -> u32 {
        a + b
    }
}

export!(Smoke);
EOF

cargo build --release --target wasm32-unknown-unknown
wasm-tools component new target/wasm32-unknown-unknown/release/smoke.wasm -o smoke.wasm
wasm-tools validate smoke.wasm

wit=$(wasm-tools component wit smoke.wasm)
echo "$wit"
if echo "$wit" | grep -q 'import '; then
    echo "component has imports; expected none" >&2
    exit 1
fi

deno eval "
import { transpile, writeFiles } from '$JCO_TRANSPILE';
const { files } = await transpile('smoke.wasm', { outDir: 'js' });
await writeFiles(files);
"
cat > run.ts <<'EOF'
import { add } from "./js/smoke.js";
const got = add(2, 3);
if (got !== 5) throw new Error(`add(2, 3) = ${got}`);
console.log("component roundtrip ok");
EOF
deno run --allow-read run.ts
