# Tools that build the NexusOS ISO.
FROM debian:trixie
RUN sed -i 's/^Components: main$/Components: main non-free-firmware/' /etc/apt/sources.list.d/debian.sources \
 && apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    mmdebstrap squashfs-tools xorriso mtools dosfstools \
    grub-common grub2-common grub-pc-bin grub-efi-amd64-bin grub-efi-amd64-signed shim-signed \
    librsvg2-bin python3 ca-certificates \
 && rm -rf /var/lib/apt/lists/*
