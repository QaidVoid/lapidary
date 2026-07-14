FROM oven/bun:1-alpine AS ui-builder
WORKDIR /src/ui
COPY ui/package.json ui/bun.lock ./
RUN bun install --frozen-lockfile
COPY ui .
RUN bun run build

FROM rust:1.97-alpine3.24 AS builder
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY . .
RUN cargo build --release --bin lapidary

FROM alpine:3.24
RUN adduser -D -H lapidary
COPY --from=builder /src/target/release/lapidary /usr/local/bin/lapidary
COPY --from=ui-builder /src/ui/dist /srv/lapidary/ui
COPY plugins /srv/lapidary/plugins
ENV LAPIDARY_UI_DIST=/srv/lapidary/ui \
    LAPIDARY_PLUGINS_DIR=/srv/lapidary/plugins
USER lapidary
EXPOSE 8480
ENTRYPOINT ["lapidary"]
