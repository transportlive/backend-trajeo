# syntax=docker/dockerfile:1
FROM rust:1-bookworm@sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d AS build
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY config ./config
# The program only needs libgcc to unwind after a panic. Rust asks for the shared one:
# this file sends the linker to the static one, and the image then needs no package of
# GCC, whose flaws (most are in its C++ library, unused here) would have to be followed.
RUN mkdir /static-libgcc && echo 'INPUT(-lgcc_eh -lgcc)' > /static-libgcc/libgcc_s.so
RUN --mount=type=cache,target=/usr/local/cargo/registry,id=bus-cargo-registry \
    --mount=type=cache,target=/target,id=bus-target-release \
    CARGO_TARGET_DIR=/target RUSTFLAGS="-L native=/static-libgcc" \
       cargo build --release --locked \
    && cp /target/release/bus-backend /bus-backend \
    && mkdir /empty
# Nothing but what the image below has.
RUN readelf -d /bus-backend | grep NEEDED \
    && ! readelf -d /bus-backend | grep NEEDED | grep -vE '\[(libc|libm|ld-linux-[a-z0-9-]+)\.so\.[0-9]+\]'

# No shell, no package manager, runs as uid 65532. The program needs libc and
# libm: this image has them, without the OpenSSL and the GCC libraries of the "cc" one,
# which nothing here uses and whose flaws would have to be followed.
FROM gcr.io/distroless/base-nossl-debian13:nonroot@sha256:a6d287ece9070d33e24682f426e24c95f3ee30ca5a5ffc0826d6be87aba0441b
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
