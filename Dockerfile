# ---- build: static musl binary ----
FROM rust:alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
# Cache dependencies separately from our own source.
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs \
    && cargo build --release --locked \
    && rm -rf src target/release/chroniclr* target/release/deps/chroniclr* target/release/.fingerprint/chroniclr-*
COPY src ./src
# COPY keeps the files' original mtimes, which can be older than the dummy
# build above; touch them so cargo can't reuse the empty `fn main() {}` binary.
RUN find src -name '*.rs' -exec touch {} + \
    && cargo build --release --locked && mkdir /data

# ---- runtime: just the binary, non-root ----
# TLS roots are compiled in (webpki-roots) and timezone data is embedded
# (chrono-tz), so nothing else is needed in the image.
FROM scratch
COPY --from=build /src/target/release/chroniclr /chroniclr
COPY --from=build --chown=10001:10001 /data /data
USER 10001:10001
ENV DATA_DIR=/data
VOLUME /data
ENTRYPOINT ["/chroniclr"]
CMD ["run"]
