# Everything the desktop tests need, on top of tools/dev/Dockerfile. The same
# packages as the images nexusos-system-test, -shell-test, -marks-test and
# -unlock-test on the build PC, in one step.
FROM nexusos-dev
RUN apt-get update && apt-get install -y --no-install-recommends \
    python3-dbusmock python3-dbus python3-gi gir1.2-glib-2.0 pipewire pipewire-pulse wireplumber pulseaudio-utils vorbis-tools \
    zbar-tools \
    xdg-desktop-portal gstreamer1.0-tools gstreamer1.0-pipewire gstreamer1.0-plugins-base gstreamer1.0-plugins-good \
    gstreamer1.0-plugins-bad gstreamer1.0-plugins-ugly gstreamer1.0-libav iproute2 freerdp3-x11 libspa-0.2-bluetooth \
    libpam-fprintd fprintd \
    xclip \
 && rm -rf /var/lib/apt/lists/*
# The keyring after a sign-in by PIN or face (smoke/keyring*.sh).
RUN apt-get update && apt-get install -y --no-install-recommends \
    gnome-keyring libpam-gnome-keyring strace \
 && rm -rf /var/lib/apt/lists/*
# nexus-backup: its engine tests and the backup scenario run the real restic.
RUN apt-get update && apt-get install -y --no-install-recommends \
    restic gnome-keyring libsecret-tools \
 && rm -rf /var/lib/apt/lists/*
