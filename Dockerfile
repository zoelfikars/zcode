# Build zcode untuk Linux tanpa memasang Rust/GTK di sistem.
FROM debian:bookworm-slim

# toolchain + dependensi runtime Tauri v2 di Linux
RUN apt-get update && apt-get install -y --no-install-recommends \
    curl ca-certificates gnupg build-essential pkg-config \
    libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev \
    libssl-dev libsoup-3.0-dev patchelf file wget \
  && rm -rf /var/lib/apt/lists/*

# Node.js (butuh Node >= 20 untuk Vite 8 / Tauri CLI)
RUN curl -fsSL https://deb.nodesource.com/setup_22.x | bash - \
  && apt-get install -y --no-install-recommends nodejs \
  && rm -rf /var/lib/apt/lists/* \
  && corepack enable

# Rust via rustup; edition 2024 di project ini butuh Rust >= 1.85
ENV RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo
ENV PATH=/usr/local/cargo/bin:$PATH
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable

WORKDIR /app
# container tetap hidup supaya bisa di-exec kapan saja
CMD ["sleep", "infinity"]