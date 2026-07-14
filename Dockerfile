FROM rust:1.97-alpine3.24 AS builder
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY . .
RUN cargo build --release --bin lapidary

FROM alpine:3.24
RUN adduser -D -H lapidary
COPY --from=builder /src/target/release/lapidary /usr/local/bin/lapidary
USER lapidary
EXPOSE 8480
ENTRYPOINT ["lapidary"]
