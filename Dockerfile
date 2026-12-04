# web-remote: the relay plus the web page in one small image (linux/amd64, linux/arm64).
#   docker run -d -p 8080:8080 ghcr.io/y49/web-remote      → http://<host>:8080
#   docker build -t web-remote .                            (build it yourself)
# Behind a reverse proxy, keep the Host header (or list the page origin in RELAY_ALLOW_ORIGINS).
# The build stages run on the build machine and cross-compile the relay, so no emulation is needed.

# Set by BuildKit; declared so the classic builder accepts it as --build-arg too.
ARG BUILDPLATFORM=linux/amd64

# Rust: the WASM protocol core for the page, and the relay binary for the target platform.
FROM --platform=$BUILDPLATFORM rust:1-bookworm AS rust
ARG TARGETARCH
ARG WASM_PACK=0.15.1
RUN rustup target add wasm32-unknown-unknown \
 && a=$(uname -m) && curl -sSfL https://github.com/rustwasm/wasm-pack/releases/download/v$WASM_PACK/wasm-pack-v$WASM_PACK-$a-unknown-linux-musl.tar.gz \
    | tar -xz --strip-components=1 -C /usr/local/cargo/bin wasm-pack-v$WASM_PACK-$a-unknown-linux-musl/wasm-pack
RUN set -eu; host=$(rustc -vV | sed -n 's/host: //p'); \
    case "${TARGETARCH:-}" in \
      arm64) t=aarch64-unknown-linux-gnu; gcc=aarch64-linux-gnu ;; \
      amd64) t=x86_64-unknown-linux-gnu; gcc=x86-64-linux-gnu ;; \
      "") t=$host ;; \
      *) echo "unsupported TARGETARCH $TARGETARCH" >&2; exit 1 ;; \
    esac; \
    if [ "$t" != "$host" ]; then \
      apt-get update && apt-get install -y --no-install-recommends gcc-$gcc libc6-dev-$TARGETARCH-cross && rm -rf /var/lib/apt/lists/*; \
      rustup target add $t; \
    fi; \
    echo $t > /target
ENV CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc \
    CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=x86_64-linux-gnu-gcc CC_x86_64_unknown_linux_gnu=x86_64-linux-gnu-gcc
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates crates
RUN wasm-pack build crates/core --target web --release --out-dir /out/core-pkg --no-pack -- --features wasm \
 && t=$(cat /target) && cargo build --release -p remote-relay --target $t && cp target/$t/release/remote-relay /out/

# Page (platform independent).
FROM --platform=$BUILDPLATFORM node:24-bookworm-slim AS web
RUN npm install -g pnpm@12
WORKDIR /src/web
COPY web/package.json web/pnpm-lock.yaml web/pnpm-workspace.yaml ./
RUN pnpm install --frozen-lockfile
COPY web ./
COPY --from=rust /out/core-pkg src/core-pkg
RUN pnpm build

# Runtime: glibc + CA certificates, non-root, no shell.
FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=rust /out/remote-relay /usr/local/bin/remote-relay
COPY --from=web /src/web/dist /app/web
ENV RELAY_LISTEN=0.0.0.0:8080 RELAY_STATIC_DIR=/app/web
EXPOSE 8080
CMD ["/usr/local/bin/remote-relay"]
