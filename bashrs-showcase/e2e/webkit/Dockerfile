FROM ubuntu:24.04
RUN apt-get update && apt-get install -y --no-install-recommends webkit2gtk-driver xvfb xauth fonts-dejavu-core dbus && rm -rf /var/lib/apt/lists/*
RUN useradd -m web
USER web
