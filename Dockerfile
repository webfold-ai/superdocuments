# The service image (Orca item 370).
#
# Multi-stage: the builder stage stages the release binaries, the runtime stage
# is the shipped image. The binaries are built by cargo where the git
# credentials for this repository's private dependencies live (the build box),
# so this image build is:
#
#   cargo build --release --features serve \
#       --bin superdocuments-serve --bin superdocuments-mcp
#   mkdir -p dist && cp target/release/superdocuments-* dist/
#   docker build --build-arg SUPERDOCUMENTS_GIT_SHA=$(git rev-parse --short=12 HEAD) \
#       -t superdocuments-serve:local .
#
# The runtime is debian-slim, runs as a non-root user, and has no toolchain.
# The base is pinned by digest (resolved from debian:trixie-slim on the build
# box on 2026-12-22); bump it deliberately, re-resolving the digest.

FROM debian@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979 AS builder
WORKDIR /staging
COPY dist/superdocuments-serve dist/superdocuments-mcp ./

FROM debian@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979 AS runtime
# ca-certificates is only needed when fetching https sources through a
# system trust store; the build links webpki roots, so it is not installed.
RUN groupadd --system --gid 10001 superdocuments \
    && useradd --system --uid 10001 --gid superdocuments \
       --home-dir /nonexistent --shell /usr/sbin/nologin superdocuments \
    && mkdir -p /srv/documents \
    && chown superdocuments:superdocuments /srv/documents
COPY --from=builder /staging/superdocuments-serve /usr/local/bin/superdocuments-serve
COPY --from=builder /staging/superdocuments-mcp /usr/local/bin/superdocuments-mcp
# The OCI labels: the revision comes in as a build argument (the same sha
# build.rs records for /version).
ARG SUPERDOCUMENTS_GIT_SHA=unknown
LABEL org.opencontainers.image.title="superdocuments-serve" \
      org.opencontainers.image.description="the superdocuments HTTP conversion API and MCP server" \
      org.opencontainers.image.source="https://github.com/webfold-ai/superdocuments" \
      org.opencontainers.image.revision=$SUPERDOCUMENTS_GIT_SHA \
      org.opencontainers.image.licenses="Apache-2.0"
USER 10001:10001
EXPOSE 8080
# Bind beyond loopback so the published port reaches the service; mount a
# settings file and a key file for anything but a local smoke test.
ENTRYPOINT ["/usr/local/bin/superdocuments-serve", "--bind", "0.0.0.0:8080"]
