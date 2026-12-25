FROM docker.io/library/rust:1.100.1-slim@sha256:391b75c3f92c9be38199a8c5b93a4e05394f1b33e288aac99f327706f918a578 AS rust
FROM docker.io/library/ubuntu:26.04@sha256:a8417def3fc37c2d8cf513fe69ef871d415a45a27847779fae461c5047710edd
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential ninja-build lld pkg-config curl ca-certificates git libapt-pkg-dev jq libarchive-tools cmake \
    libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev libfontconfig-dev libfreetype-dev \
    libvulkan1 mesa-vulkan-drivers libgl1 libegl1 libgl1-mesa-dri \
    libx11-6 libx11-xcb1 libxcursor1 libxrandr2 libxi6 libwayland-client0 \
    libwayland-cursor0 libwayland-egl1 libdbus-1-3 \
    && rm -rf /var/lib/apt/lists/*
COPY --from=rust /usr/local/rustup /opt/rustup
COPY --from=rust /usr/local/cargo/bin/ /usr/local/bin/
ENV RUSTUP_HOME=/opt/rustup PATH=/usr/local/bin:/usr/local/sbin:/usr/sbin:/usr/bin:/sbin:/bin
WORKDIR /opt/bootstrap
COPY rust-toolchain.toml ./
COPY scripts/setup-dev.sh scripts/dev-env.sh ./scripts/
# Name the pinned toolchain: cargo install warns when the toolchain file picks it.
RUN toolchain=$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml) \
    && cargo "+$toolchain" install --root /usr/local cargo-llvm-cov --version 0.9.4 --locked \
    && scripts/setup-dev.sh \
    && dpkg-query -W > /opt/pkgdeck-os-packages.txt
RUN apt-get update && apt-get install -y --no-install-recommends xvfb xdotool fonts-dejavu-core && rm -rf /var/lib/apt/lists/*
WORKDIR /workspace
ENV CARGO_HOME=/cache/cargo HOME=/tmp/pkgdeck-home
CMD ["scripts/verify.sh", "full"]
