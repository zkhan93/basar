# The toolchain image plus a cross-compiler for the Pi (64-bit Raspberry Pi
# OS, Debian bookworm: glibc 2.36 on both sides, so the binaries just run).
# Built by tools/build-nodes.sh --pi; nothing to do by hand.
FROM raneen-dev
RUN apt-get update \
 && apt-get install -y --no-install-recommends gcc-aarch64-linux-gnu g++-aarch64-linux-gnu libc6-dev-arm64-cross \
 && rm -rf /var/lib/apt/lists/* \
 && rustup target add aarch64-unknown-linux-gnu
ENV CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
    CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc \
    CXX_aarch64_unknown_linux_gnu=aarch64-linux-gnu-g++ \
    AR_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ar
