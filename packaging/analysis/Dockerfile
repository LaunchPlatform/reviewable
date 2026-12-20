# Build only from a trusted Reviewable checkout, never from the reviewed tree.
FROM rust:1.99.1-trixie@sha256:8a4e90c7946b74626488b1446f712c0fe0ed1a596cbd3d871684bc9c5433ae07 AS tools
RUN rustup component add rust-analyzer rust-src

FROM tools AS build
WORKDIR /build
COPY Cargo.toml Cargo.lock LICENSE rust-toolchain.toml ./
COPY src src
COPY reviewable-model reviewable-model
COPY assets assets
COPY examples examples
RUN CARGO_PROFILE_DEV_DEBUG=0 cargo build --locked --features analysis-worker --example analysis-worker

FROM tools
COPY --chmod=0555 --from=build /build/target/debug/examples/analysis-worker /usr/local/bin/analysis-worker
ENV HOME=/tmp CARGO_HOME=/tmp/cargo CARGO_TARGET_DIR=/tmp/target CARGO_NET_OFFLINE=true
WORKDIR /tmp
USER 65534:65534
ENTRYPOINT ["/usr/bin/timeout", "-k", "5", "120", "/usr/local/bin/analysis-worker"]
