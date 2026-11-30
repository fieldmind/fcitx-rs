FROM ubuntu:26.10

RUN apt-get update -qq && \
    DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends \
      build-essential cargo rustc dpkg-dev pkg-config ca-certificates \
      libglib2.0-dev libcairo2-dev libpango1.0-dev \
      libgtk-3-dev libgtk-4-dev libwayland-dev libxkbcommon-dev \
      qt6-base-dev qt6-base-private-dev python3 && \
    rm -rf /var/lib/apt/lists/*
