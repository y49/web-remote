# web-remote: the relay plus the web page in one small image.
#   docker build -t web-remote .
#   docker run -d -p 8080:8080 web-remote      → http://<host>:8080
# Behind a reverse proxy, keep the Host header (or list the page origin in RELAY_ALLOW_ORIGINS).

# Rust: the WASM protocol core for the page, and the relay binary.
FROM rust:1-bookworm AS rust
RUN rustup target add wasm32-unknown-unknown && cargo install --locked wasm-pack --version 0.15.1
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates crates
RUN wasm-pack build crates/core --target web --release --out-dir /out/core-pkg --no-pack -- --features wasm \
 && cargo build --release -p remote-relay && cp target/release/remote-relay /out/

# Page.
FROM node:24-bookworm-slim AS web
RUN npm install -g pnpm@12
WORKDIR /src/web
COPY web/package.json web/pnpm-lock.yaml web/pnpm-workspace.yaml ./
RUN pnpm install --frozen-lockfile
COPY web ./
COPY --from=rust /out/core-pkg src/core-pkg
RUN pnpm build

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 relay
COPY --from=rust /out/remote-relay /usr/local/bin/remote-relay
COPY --from=web /src/web/dist /app/web
USER relay
ENV RELAY_LISTEN=0.0.0.0:8080 RELAY_STATIC_DIR=/app/web
EXPOSE 8080
CMD ["remote-relay"]
