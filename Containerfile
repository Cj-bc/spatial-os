# Development environment for spatial-os.
# Build: wslc build -t spatial-os-dev -f Containerfile container
# The build context is ./container, so the repository is never copied into the image.

ARG RUST_VERSION=1.100.1
ARG DENO_VERSION=2.9.8

FROM docker.io/denoland/deno:bin-${DENO_VERSION} AS deno

FROM docker.io/library/rust:${RUST_VERSION}-slim AS wasm-tools
ARG WASM_TOOLS_VERSION=1.264.0
RUN cargo install --locked --root /out "wasm-tools@${WASM_TOOLS_VERSION}"

FROM docker.io/library/rust:${RUST_VERSION}-slim

ARG JCO_TRANSPILE_VERSION=0.25.0

ENV JCO_TRANSPILE="npm:@bytecodealliance/jco-transpile@${JCO_TRANSPILE_VERSION}" \
    DENO_DIR=/home/dev/.cache/deno \
    DENO_NO_UPDATE_CHECK=1 \
    CARGO_TERM_COLOR=always

# The base image leaves CARGO_HOME and RUSTUP_HOME world-writable, so no chown layer is needed.
# Components are built for wasm32-unknown-unknown and wrapped with
# `wasm-tools component new`, so they carry no ambient WASI imports.
RUN rustup target add wasm32-unknown-unknown \
 && rustup component add rustfmt clippy \
 && useradd --create-home --uid 1000 dev

COPY --from=deno /deno /usr/local/bin/deno
COPY --from=wasm-tools /out/bin/wasm-tools /usr/local/bin/wasm-tools
COPY --chmod=755 check.sh /usr/local/bin/spatial-os-check

USER dev

# Proves the toolchain end to end, then drops the caches it filled.
# The caches belong in named volumes, not the image. The empty directories stay,
# owned by dev, so a fresh volume mounted there inherits that owner.
RUN spatial-os-check \
 && rm -rf "$CARGO_HOME/registry" "$CARGO_HOME/git" "$DENO_DIR" \
 && mkdir -p "$CARGO_HOME/registry" "$DENO_DIR"

WORKDIR /work
CMD ["bash"]
