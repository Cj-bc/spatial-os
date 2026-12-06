# spatial-os
experimental spatial os using wasm for portability and security. project name is not decided yet.

## Development environment

The toolchain runs inside a container so that build tools and npm code never run on the host. On Windows the runtime is `wslc`. On Linux use whichever of `podman` or `docker` you have. The commands below take the same arguments in all three.

| Tool | Version | Pinned in |
| --- | --- | --- |
| Rust | 1.100.1 | `Containerfile`, `rust-toolchain.toml` |
| wasm-tools | 1.264.0 | `Containerfile` |
| wit-bindgen (crate) | 0.64.0 | component `Cargo.toml` files |
| Deno | 2.9.8 | `Containerfile` |
| @bytecodealliance/jco-transpile | 0.25.0 | `Containerfile` (`$JCO_TRANSPILE`) |

Components target `wasm32-unknown-unknown` and are wrapped with `wasm-tools component new`. That keeps WASI imports out of them, which the host relies on to reject unexpected imports.

The image carries jco's transpile library, not the full `jco` CLI. The CLI also pulls in componentize-js, TypeScript and other tools this project does not use, about 300 MB more.

Build the image. The build runs `container/check.sh`, which compiles a one-function component, checks that it has no imports, transpiles it, and calls it from Deno. A successful build means the toolchain works.

```sh
wslc build -t spatial-os-dev -f Containerfile container
```

Open a shell with the repository mounted at `/work`. The named volumes hold the cargo and Deno caches between runs, and the image itself ships with both caches empty. In PowerShell, write `${PWD}` for the current directory.

```sh
wslc run --rm -it \
  -v "$PWD:/work" \
  -v spatial-os-cargo:/usr/local/cargo/registry \
  -v spatial-os-deno:/home/dev/.cache/deno \
  spatial-os-dev
```

Add `--network none` once dependencies are cached to build fully offline. Rerun the toolchain check with `spatial-os-check`. Transpile from Deno by importing `transpile` from the `$JCO_TRANSPILE` specifier. `container/check.sh` shows how.

On Linux with rootless Podman, add `--userns=keep-id` so files written to `/work` belong to your user.
