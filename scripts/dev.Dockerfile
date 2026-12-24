# Development image: the Rust toolchain with the linters and the dependency check.
FROM rust:1-bookworm@sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d
RUN rustup component add rustfmt clippy
ARG CARGO_DENY=0.22.3
RUN set -eu; \
    case "$(uname -m)" in \
      aarch64) sum=7058ed596d0c395c793f8b9da2a5f9c1701bcf80988bead0e3774b30fc15b68d ;; \
      x86_64) sum=f035cdae94653ba549241b4ef9e442b35649e9f7f5c1ee462381571763a9ff8c ;; \
    esac; \
    name="cargo-deny-${CARGO_DENY}-$(uname -m)-unknown-linux-musl"; \
    curl -fsSL -o /tmp/deny.tar.gz \
      "https://github.com/EmbarkStudios/cargo-deny/releases/download/${CARGO_DENY}/${name}.tar.gz"; \
    echo "$sum  /tmp/deny.tar.gz" | sha256sum -c -; \
    tar -xzf /tmp/deny.tar.gz -C /usr/local/cargo/bin --strip-components=1 "${name}/cargo-deny"; \
    rm /tmp/deny.tar.gz
