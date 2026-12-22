# Build images for esp-xip-modules (podman or docker).
#
#   podman build --target host-build -t xip-host-build .
#   podman build --target bin --output type=local,dest=target/out .
ARG IDF_IMAGE=docker.io/espressif/idf:v6.0.2
ARG ESPUP_VERSION=0.19.0

FROM rust:1-slim-trixie AS host-build

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    git \
    linux-libc-dev \
    musl-tools \
    python3 \
    && rm -rf /var/lib/apt/lists/* \
    && ln -sfn /usr/include/linux /usr/include/x86_64-linux-musl/linux \
    && ln -sfn /usr/include/asm-generic /usr/include/x86_64-linux-musl/asm-generic \
    && ln -sfn /usr/include/x86_64-linux-gnu/asm /usr/include/x86_64-linux-musl/asm

RUN rustup target add x86_64-unknown-linux-musl && \
    cargo install --locked cbindgen && \
    cargo install --git https://github.com/costinm/fval --locked fval-gen

WORKDIR /src
COPY api ./api
COPY include ./include
COPY modules ./modules
COPY scripts ./scripts
COPY crates ./crates

ENV CARGO_TARGET_DIR=/src/target/ci-host
RUN XIP_RUNTIME_VERSION=1 ./scripts/gen.sh

RUN set -eu; \
    RUSTFLAGS="-C target-feature=+crt-static" \
    CC_x86_64_unknown_linux_musl=musl-gcc \
    CARGO_PROFILE_RELEASE_DEBUG=0 \
    CARGO_PROFILE_RELEASE_STRIP=symbols \
    cargo build --locked --release --target x86_64-unknown-linux-musl \
    --manifest-path crates/Cargo.toml -p dmesh-cli --bin dmesh-cli -p xip-runtime-host --bin xip-host && \
    for bin in /src/target/ci-host/x86_64-unknown-linux-musl/release/dmesh-cli /src/target/ci-host/x86_64-unknown-linux-musl/release/xip-host; do \
        [ -x "$bin" ] || { echo "ERROR: missing executable $bin" >&2; exit 1; }; \
        readelf -h "$bin" >/dev/null; \
        if readelf -lW "$bin" | grep -F INTERP >/dev/null; then \
            echo "ERROR: $bin has PT_INTERP (dynamic loader)" >&2; exit 1; \
        fi; \
        if readelf -dW "$bin" | grep -F '(NEEDED)' >/dev/null; then \
            echo "ERROR: $bin has DT_NEEDED dependencies" >&2; exit 1; \
        fi; \
        if readelf -SW "$bin" | grep -E '[[:space:]]\.(symtab|debug_)' >/dev/null; then \
            echo "ERROR: $bin is not stripped" >&2; exit 1; \
        fi; \
    done

FROM ${IDF_IMAGE} AS build-env
ARG ESPUP_VERSION

RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | \
    sh -s -- -y --default-toolchain none --profile minimal --no-modify-path && \
    curl -fsSL "https://github.com/esp-rs/espup/releases/download/v${ESPUP_VERSION}/espup-x86_64-unknown-linux-gnu.zip" -o /tmp/espup.zip && \
    python3 -m zipfile -e /tmp/espup.zip /usr/local/bin && \
    chmod +x /usr/local/bin/espup && \
    rm -f /tmp/espup.zip && \
    /root/.cargo/bin/rustup --version && \
    PATH="/root/.cargo/bin:${PATH}" espup install --targets esp32,esp32s3,esp32c6 --export-file /opt/esp/export-esp.sh

ENV PATH="/root/.cargo/bin:${PATH}"
ENV XIP_RUST_ESP_BIN=/root/.rustup/toolchains/esp/bin
WORKDIR /src

FROM build-env AS build
COPY . /src
RUN bash -c '. "$IDF_PATH/export.sh" >/dev/null 2>&1 && \
    CARGO_NET_OFFLINE=false XIP_RUNTIME_VERSION=1 scripts/build.sh esp32 && \
    CARGO_NET_OFFLINE=false XIP_RUNTIME_VERSION=1 scripts/build.sh esp32s3 && \
    CARGO_NET_OFFLINE=false XIP_RUNTIME_VERSION=1 scripts/build.sh esp32c6'

FROM scratch AS bin
COPY --from=host-build /src/target/ci-host/x86_64-unknown-linux-musl/release/dmesh-cli /bin/dmesh-cli
COPY --from=host-build /src/target/ci-host/x86_64-unknown-linux-musl/release/xip-host /bin/xip-host
COPY --from=host-build /src/target/schemas /share/mesh/schemas
COPY --from=build /src/target/out/ /firmware/
ENV PATH=/bin
