FROM ubuntu:26.10
RUN apt-get update -qq && \
    DEBIAN_FRONTEND=noninteractive apt-get install -y -qq lxc ca-certificates && \
    rm -rf /var/lib/apt/lists/*
