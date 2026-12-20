FROM rust:1.100.1-alpine3.25 AS builder
RUN apk add --no-cache build-base cmake
WORKDIR /app

COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY src/ src/
COPY templates/ templates/
COPY static/ static/
ARG CATALOG=tmdb
RUN cargo build --release --locked --no-default-features --features "$CATALOG" --target-dir /app/target

FROM alpine:3.25
RUN apk add --no-cache ca-certificates libgcc \
    && adduser -D -H -u 10001 app \
    && mkdir /data \
    && chown app:app /data
COPY --from=builder /app/target/release/nathans-movie-db /usr/local/bin/nathans-movie-db
COPY --from=builder /app/static/*.LICENSE /usr/share/licenses/nathans-movie-db/

ENV BIND_ADDR=0.0.0.0:8080 DATA_DIR=/data
EXPOSE 8080/tcp
USER app
ENTRYPOINT ["/usr/local/bin/nathans-movie-db"]
