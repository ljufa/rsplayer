# Must match rust-toolchain.toml (checked by `cargo make check_toolchain_pins`).
# Baked in so jobs do not download the toolchain on every run.
ARG RUST_VERSION=1.99.1
FROM rust:${RUST_VERSION}-slim-bookworm

RUN apt-get update && apt-get install -y --no-install-recommends \
    git pkg-config ca-certificates curl wget file \
    libwebkit2gtk-4.1-dev \
    libsoup-3.0-dev \
    libjavascriptcoregtk-4.1-dev \
    libasound2-dev \
    libfreeaptx0 \
    libappindicator3-dev \
    librsvg2-dev \
    libfuse2 \
    docker.io \
    libssl-dev \
    binaryen \
    && rm -rf /var/lib/apt/lists/* \
    && rm -f /usr/share/glib-2.0/schemas/org.freedesktop.ColorHelper.gschema.xml

RUN rustup target add wasm32-unknown-unknown
RUN curl -fsSL https://deb.nodesource.com/setup_lts.x | bash - \
    && apt-get install -y --no-install-recommends nodejs \
    && rm -rf /var/lib/apt/lists/*
RUN npm install -g tailwindcss @tailwindcss/cli

RUN curl -L --proto '=https' --tlsv1.2 -sSf https://raw.githubusercontent.com/cargo-bins/cargo-binstall/main/install-from-binstall-release.sh | bash
RUN cargo install cross --locked
RUN cargo install cargo-deb --locked
RUN cargo install cargo-generate-rpm --locked
RUN cargo install cargo-packager --locked
RUN cargo install tauri-cli --locked
# dx must match the dioxus crate version in Cargo.lock.
ARG DX_VERSION=0.7.10
RUN cargo install dioxus-cli --version ${DX_VERSION} --locked
RUN cargo install cargo-make --locked

