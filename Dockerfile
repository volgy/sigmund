# Build context contains the two tested release binaries, one per architecture.
FROM ubuntu:24.04
ARG TARGETARCH
COPY --chmod=755 ${TARGETARCH}/sigmund-server /usr/local/bin/sigmund-server
USER 10001:10001
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/sigmund-server", "--bind", "0.0.0.0:8080", "--recordings", "/recordings"]
