# The service image (Orca item 370).
#
# Multi-stage: the builder stage stages and strips the release binaries, the
# runtime stage is the shipped image. The binaries are built by cargo where the
# git credentials for this repository's private dependencies live (the build
# box), so this image build is:
#
#   cargo build --release --features serve \
#       --bin superdocuments-serve --bin superdocuments-mcp
#   mkdir -p dist && cp target/release/superdocuments-* dist/
#   docker build -t superdocuments-serve:local .
#
# The runtime is debian-slim, runs as a non-root user, and has no toolchain.

FROM debian:trixie-slim AS builder
WORKDIR /staging
COPY dist/superdocuments-serve dist/superdocuments-mcp ./

FROM debian:trixie-slim AS runtime
# ca-certificates is only needed when fetching https sources through a
# system trust store; the build links webpki roots, so it is not installed.
RUN groupadd --system --gid 10001 superdocuments \
    && useradd --system --uid 10001 --gid superdocuments \
       --home-dir /nonexistent --shell /usr/sbin/nologin superdocuments \
    && mkdir -p /srv/documents \
    && chown superdocuments:superdocuments /srv/documents
COPY --from=builder /staging/superdocuments-serve /usr/local/bin/superdocuments-serve
COPY --from=builder /staging/superdocuments-mcp /usr/local/bin/superdocuments-mcp
USER 10001:10001
EXPOSE 8080
# Bind beyond loopback so the published port reaches the service; mount a
# settings file and a key file for anything but a local smoke test.
ENTRYPOINT ["/usr/local/bin/superdocuments-serve", "--bind", "0.0.0.0:8080"]
