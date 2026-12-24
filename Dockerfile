# syntax=docker/dockerfile:1
FROM rust:1-bookworm@sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d AS build
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY config ./config
RUN --mount=type=cache,target=/usr/local/cargo/registry,id=bus-cargo-registry \
    --mount=type=cache,target=/target,id=bus-target-release \
    CARGO_TARGET_DIR=/target cargo build --release --locked \
    && cp /target/release/bus-backend /bus-backend \
    && mkdir /empty

# No shell, no package manager, runs as uid 65532.
FROM gcr.io/distroless/cc-debian12:nonroot@sha256:9dac0a79194e45a7da0158a9c6da57b217585af0786db3845d1f0ec1a0dd182f
COPY --from=build /bus-backend /bus-backend
# A new volume mounted on /data takes the owner of this directory.
COPY --from=build --chown=65532:65532 /empty /data
ENV DATA_DIR=/data
# Freed memory goes back to the system after a second. The server bounds what it
# holds by itself; this only keeps the peaks of its threads from adding up.
# Zero instead of a second costs a third of the requests per second.
# Two arenas, one for each worker: the default is four for each processor of the
# computer, and each keeps free pages of its own.
# No huge pages: when a part of one is freed, the whole still counts for the
# container, 25 MB at rest and 100 MB with 3,000 sockets.
ENV _RJEM_MALLOC_CONF=background_thread:true,dirty_decay_ms:1000,muzzy_decay_ms:0,thp:never,narenas:2
VOLUME /data
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=3s --start-period=60s CMD ["/bus-backend", "healthcheck"]
ENTRYPOINT ["/bus-backend"]
CMD ["serve"]
