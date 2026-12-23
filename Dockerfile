# Build context contains the two tested release binaries, one per architecture.
# Generate the S3 trust bundle once, without running target-architecture binaries.
FROM --platform=$BUILDPLATFORM ubuntu:24.04 AS certs
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates

FROM ubuntu:24.04
ARG TARGETARCH
COPY --from=certs /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/
COPY --chmod=755 ${TARGETARCH}/sigmund-server /usr/local/bin/sigmund-server
USER 10001:10001
EXPOSE 8080
ENV SIGMUND_DEFAULT_BIND=0.0.0.0:8080
ENTRYPOINT ["/usr/local/bin/sigmund-server"]
