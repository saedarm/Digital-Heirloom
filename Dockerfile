# ---- Build: compile the server and the browser (wasm) app with the Dioxus CLI ----
FROM rust:1-bookworm AS build
RUN rustup target add wasm32-unknown-unknown
# Prebuilt Dioxus CLI (much faster than compiling it).
RUN curl -L --proto '=https' --tlsv1.2 -sSf \
      https://raw.githubusercontent.com/cargo-bins/cargo-binstall/main/install-from-binstall-release.sh | bash \
 && cargo binstall -y --locked dioxus-cli@0.7.10
WORKDIR /app
COPY . .
RUN dx bundle --platform web --release \
 && mkdir /out \
 && cp -r "$(dirname "$(find target/dx -path '*release*' -type f -name server | head -n1)")"/. /out/

# ---- Run: small image with ffmpeg for audio editing ----
FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ffmpeg ca-certificates \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=build /out/ /app/
ENV IP=0.0.0.0 PORT=8080 DATA_DIR=/data
EXPOSE 8080
CMD ["/app/server"]
