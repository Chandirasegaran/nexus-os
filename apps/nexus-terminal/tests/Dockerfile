# The build image plus the programs the terminal is tested with and compared to.
#   docker build -t nexusos-terminal-test apps/nexus-terminal/tests
FROM nexusos-dev
RUN apt-get update && apt-get install -y --no-install-recommends \
    zsh zsh-autosuggestions zsh-syntax-highlighting vim-tiny htop less tmux git \
    fonts-noto-color-emoji fonts-noto-cjk ptyxis dbus-x11 ncurses-bin ncurses-term \
 && usermod -s /usr/bin/zsh root && rm -rf /var/lib/apt/lists/*
