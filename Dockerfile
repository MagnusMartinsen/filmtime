FROM rust@sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d AS build
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY static ./static
RUN --mount=type=cache,target=/build/target --mount=type=cache,target=/usr/local/cargo/registry touch src/main.rs && cargo test --release --locked && cargo build --release --locked && cp target/release/filmkvall /build/filmkvall
FROM debian@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl && rm -rf /var/lib/apt/lists/*
COPY --from=build /build/filmkvall /usr/local/bin/filmkvall
RUN mkdir -p /data && chown 1000:1000 /data
VOLUME /data
USER 1000:1000
EXPOSE 8110
HEALTHCHECK --interval=30s --timeout=5s CMD curl -fsS http://127.0.0.1:8110/health || exit 1
CMD ["filmkvall"]
