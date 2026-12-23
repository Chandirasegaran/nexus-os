FROM nexusos-shell-test
RUN apt-get update && apt-get install -y --no-install-recommends xdg-desktop-portal gstreamer1.0-tools gstreamer1.0-pipewire gstreamer1.0-plugins-base gstreamer1.0-plugins-good libspa-0.2-bluetooth \
 && rm -rf /var/lib/apt/lists/*
