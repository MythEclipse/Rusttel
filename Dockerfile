FROM node:22-bookworm-slim AS frontend
WORKDIR /app
COPY package.json package-lock.json* ./
RUN npm ci || npm install
COPY resources ./resources
COPY vite.config.* tsconfig*.json ./
RUN npm run build

FROM rust:1-bookworm AS builder
WORKDIR /app
RUN apt-get update && apt-get install -y --no-install-recommends pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY database ./database
COPY config ./config
RUN cargo build --release

FROM debian:bookworm-slim
WORKDIR /app
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libssl3 && rm -rf /var/lib/apt/lists/*
COPY --from=builder /app/target/release/rusttel /usr/local/bin/rusttel
COPY --from=frontend /app/public/build ./public/build
COPY config ./config
COPY resources ./resources
RUN mkdir -p storage/app/telemetry storage/cache/blocks storage/logs
ENV APP_ENV=production \
    APP_URL=http://localhost:8000 \
    TELEMETRY_STORAGE=tiered \
    HOT_RETENTION=7d \
    UPLOAD_POLICY=on_close
EXPOSE 8000 4317 4318
CMD ["rusttel", "serve"]
