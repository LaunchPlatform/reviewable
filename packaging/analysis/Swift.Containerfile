# Build only the embedded worker. Bookworm's glibc is compatible with Noble.
FROM docker.io/library/rust:1.99.1-bookworm@sha256:e6f2cff35d0f309acf8433b4f05878ed77092602c5065cc81801177da0bb3a9c AS build
COPY . /build/
RUN cd /build && cargo build --locked --release

FROM docker.io/library/swift:6.2.3-noble@sha256:6dd90eb2359663a2cde8f03e9951f488b23134b3b8fce20e9dcb6cada75dd803 AS tools
COPY --from=build /build/target/release/analysis-worker /usr/local/bin/
# Keep SourceKit, the compiler and Linux SDK. No package manager or shell.
RUN set -eu; mkdir -p /runtime/usr/lib/swift; \
    cp -a --parents /usr/bin/sourcekit-lsp /usr/bin/swiftc /usr/bin/swift-driver /usr/bin/swift-frontend /usr/bin/timeout /usr/local/bin/analysis-worker /usr/include /usr/lib/clang/17/include /usr/lib/libsourcekitdInProc.so /usr/lib/libIndexStore.so* /usr/lib/libSwiftSourceKit* /usr/lib/libswiftDemangle.so /runtime; \
    for d in /usr/lib/swift/*; do case "$d" in */embedded|*/pm|*/FrameworkABIBaseline) continue;; esac; cp -a "$d" /runtime/usr/lib/swift/; done; \
    export LD_LIBRARY_PATH=/usr/lib/swift/linux:/usr/lib; \
    for exe in /runtime/usr/bin/* /runtime/usr/local/bin/* /runtime/usr/lib/*.so /usr/lib/swift/linux/*.so; do \
      ldd "$exe" | awk '{for(i=1;i<=NF;i++) if ($i ~ /^\/(usr\/)?lib/ && $i !~ /^\/usr\/lib\/swift\//) print $i}'; \
    done | sort -u | xargs -r cp -L --parents -t /runtime

FROM scratch
COPY --from=tools /runtime/ /
ENV PATH=/usr/bin HOME=/tmp LD_LIBRARY_PATH=/usr/lib/swift/linux:/usr/lib
WORKDIR /tmp
USER 65534:65534
ENTRYPOINT ["/usr/bin/timeout", "-k", "5", "120", "/usr/local/bin/analysis-worker"]
