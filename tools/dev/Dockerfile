# Build and test environment. Matches the target system, Debian 13.
FROM debian:trixie
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential pkg-config curl ca-certificates git clang mold \
    libwayland-dev libxkbcommon-dev libinput-dev libudev-dev libseat-dev \
    libgbm-dev libdrm-dev libegl-dev libgles-dev libpixman-1-dev libpam0g-dev \
    libdbus-1-dev libpipewire-0.3-dev libfontconfig-dev libgstreamer1.0-dev \
    mesa-vulkan-drivers libgl1-mesa-dri libegl1 libgles2 \
    xvfb xauth xdotool imagemagick x11-utils libx11-6 libx11-xcb1 libxcursor1 libxi6 libxrandr2 libxkbcommon-x11-0 \
    foot weston wayland-utils wl-clipboard wtype xwayland x11-apps \
    fonts-dejavu-core procps strace grim dmz-cursor-theme xterm firefox-esr python3 swaylock libnotify-bin unicode-data libheif-examples fonts-noto-color-emoji wl-clipboard xdg-utils dbus curl \
    cups cups-client cups-filters cups-ipp-utils avahi-daemon \
    bubblewrap libarchive-tools 7zip unar par2 xz-utils \
 && rm -rf /var/lib/apt/lists/*
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal -c clippy -c rustfmt --default-toolchain 1.100.1 \
 && chmod -R a+rwX /opt/cargo /opt/rustup
WORKDIR /src
