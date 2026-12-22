# The launcher can prepend a separate stage containing locked crates.io packages.
FROM docker.io/library/rust:1.99.1-trixie@sha256:8a4e90c7946b74626488b1446f712c0fe0ed1a596cbd3d871684bc9c5433ae07 AS build
RUN rustup component add rust-analyzer rust-src
COPY Cargo.toml Cargo.lock /build/
COPY src/ /build/src/
# Only copy the executables, sysroot and their dynamic dependencies.
RUN set -eu; cd /build; cargo build --locked --release; root="$(rustc --print sysroot)"; dest=/runtime/opt/rust; \
    mkdir -p "$dest/bin" /runtime/usr/local/bin /runtime/usr/bin; \
    cp "$root/bin/rust-analyzer" "$root/bin/rustc" "$root/bin/cargo" "$dest/bin"; \
    cp -a "$root/lib" "$dest/"; \
    cp target/release/analysis-worker /runtime/usr/local/bin/; \
    cp /usr/bin/timeout /runtime/usr/bin/; \
    for exe in "$root/bin/rust-analyzer" "$root/bin/rustc" "$root/bin/cargo" /usr/bin/timeout target/release/analysis-worker; do \
      ldd "$exe" | awk '{for(i=1;i<=NF;i++) if ($i ~ /^\/(usr\/)?lib/) print $i}' | xargs -r cp -L --parents -t /runtime; \
    done

FROM scratch
COPY --from=build /runtime/ /
ENV PATH=/opt/rust/bin HOME=/tmp CARGO_HOME=/tmp/cargo CARGO_TARGET_DIR=/tmp/target CARGO_NET_OFFLINE=true
WORKDIR /tmp
USER 65534:65534
ENTRYPOINT ["/usr/bin/timeout", "-k", "5", "120", "/usr/local/bin/analysis-worker"]
