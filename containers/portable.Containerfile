# Builds the Rust programs for the AppImage and Snap. They use the host's glibc,
# so they only start where it is at least as new as the build system's. Ubuntu
# 22.04 is the oldest Ubuntu LTS in standard support, and its glibc 2.35 sets
# the minimum. The APT headers are left out on purpose: the packages ship the APT
# reader from scripts/bundle-apt.sh, built with a newer APT.
FROM docker.io/library/rust:1.100.1-slim@sha256:391b75c3f92c9be38199a8c5b93a4e05394f1b33e288aac99f327706f918a578 AS rust
FROM docker.io/library/ubuntu:22.04@sha256:b000e69a50ff940390233025e7a337fb8469b509e2334fa4d018ac30f3e18cdb
ENV DEBIAN_FRONTEND=noninteractive
COPY scripts/ci/apt-mirrors.sh /opt/pkgdeck/apt-mirrors.sh
RUN bash /opt/pkgdeck/apt-mirrors.sh
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential pkg-config ca-certificates \
    libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev libfontconfig-dev libfreetype-dev \
    libxcursor1 libxi6 \
    && rm -rf /var/lib/apt/lists/*
COPY --from=rust /usr/local/rustup /opt/rustup
COPY --from=rust /usr/local/cargo/bin/ /usr/local/bin/
ENV RUSTUP_HOME=/opt/rustup PATH=/usr/local/bin:/usr/local/sbin:/usr/sbin:/usr/bin:/sbin:/bin
WORKDIR /opt/bootstrap
COPY rust-toolchain.toml ./
# Running cargo here installs the toolchain rust-toolchain.toml names.
RUN cargo --version && rustc --version
WORKDIR /workspace
ENV CARGO_HOME=/cache/cargo HOME=/tmp/pkgdeck-home
CMD ["cargo", "build", "--workspace", "--release", "--locked"]
