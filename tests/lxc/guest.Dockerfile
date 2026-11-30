FROM ubuntu:26.10
RUN apt-get update -qq && \
    DEBIAN_FRONTEND=noninteractive apt-get install -y -qq \
      libgtk-3-0t64 libgtk-4-1 libqt6gui6 libqt6core6t64 \
      python3 python3-gi dconf-cli libglib2.0-bin desktop-file-utils && \
    rm -rf /var/lib/apt/lists/*
