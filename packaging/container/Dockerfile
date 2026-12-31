# Build with the verified native release DEB in an otherwise empty context.
FROM ubuntu:24.04
LABEL org.opencontainers.image.title="jobctl" \
      org.opencontainers.image.description="Coordinate coding agents from a local terminal" \
      org.opencontainers.image.source="https://github.com/cjs675/jobctl" \
      org.opencontainers.image.licenses="GPL-3.0-only"

RUN --mount=type=bind,source=jobctl.deb,target=/tmp/jobctl.deb \
    apt-get update && \
    DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends ca-certificates /tmp/jobctl.deb && \
    rm -rf /var/lib/apt/lists/* && \
    install -d -o ubuntu -g ubuntu /data /work

USER ubuntu
ENV HOME=/home/ubuntu JOBCTL_HOME=/data/jobctl
WORKDIR /work
ENTRYPOINT ["jobctl"]
