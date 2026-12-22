#!/usr/bin/env bash
# Runs tests/arm64.rs in an emulated AArch64 Linux. Needs Docker, and once:
#   rustup target add aarch64-unknown-linux-gnu
set -euo pipefail
cd "$(dirname "$0")/../.."

docker build --quiet --tag qmerge-arm64-test - >/dev/null <<'DOCKERFILE'
FROM ubuntu:24.04
RUN apt-get update -qq && apt-get install -y -qq --no-install-recommends qemu-user gcc libc6-dev gcc-aarch64-linux-gnu libc6-dev-arm64-cross >/dev/null && rm -rf /var/lib/apt/lists/*
DOCKERFILE

cargo fetch --locked --target aarch64-unknown-linux-gnu
docker run --rm --network none --user "$(id -u):$(id -g)" \
    --volume "$PWD:/work" --workdir /work --volume "$PWD/../data:/data:ro" --volume "$PWD/../log:/log:ro" \
    --volume "${RUSTUP_HOME:-$HOME/.rustup}:/rustup:ro" --env RUSTUP_HOME=/rustup \
    --volume "${CARGO_HOME:-$HOME/.cargo}/registry:/cargo/registry:ro" --env CARGO_HOME=/cargo \
    --volume "${CARGO_HOME:-$HOME/.cargo}/git:/cargo/git:ro" \
    --env CARGO_TARGET_DIR=/work/target/arm64 \
    --env CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
    --env CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER="qemu-aarch64 -L /usr/aarch64-linux-gnu" \
    --env PATH="/rustup/toolchains/$(rustup show active-toolchain | cut -d' ' -f1)/bin:/usr/bin:/bin" \
    qmerge-arm64-test \
    cargo test --offline --package qmerge-runtime --test arm64 --target aarch64-unknown-linux-gnu -- "$@"
