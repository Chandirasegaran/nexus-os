# Keys as on Windows: Ctrl+arrows by word, Ctrl+Backspace, Home, End, Delete,
# and Shift+arrows to select (needs a terminal that sends those keys).
if (( NEXUS_ZSH_KEYS )); then
  bindkey -e
  bindkey '^[[1;5C' forward-word
  bindkey '^[[1;5D' backward-word
  bindkey '^H' backward-kill-word
  bindkey '^[[3;5~' kill-word
  bindkey '^[[H' beginning-of-line '^[OH' beginning-of-line '^[[1~' beginning-of-line
  bindkey '^[[F' end-of-line '^[OF' end-of-line '^[[4~' end-of-line
  bindkey '^[[3~' delete-char

  _nexus-select() {
    (( REGION_ACTIVE )) || zle set-mark-command
    zle ${WIDGET#nexus-select-}
    zle_highlight=(region:standout)
  }
  () {
    local key widget
    for widget key in backward-char '^[[1;2D' forward-char '^[[1;2C' beginning-of-line '^[[1;2H' \
        end-of-line '^[[1;2F' backward-word '^[[1;6D' forward-word '^[[1;6C'; do
      zle -N nexus-select-$widget _nexus-select
      bindkey $key nexus-select-$widget
    done
  }
  # A plain arrow ends the selection; Backspace or Delete removes it. These call
  # the widgets by name (not ".name") so that suggestions can wrap them.
  _nexus-move() { REGION_ACTIVE=0; zle ${WIDGET#nexus-move-} }
  () {
    local key widget
    for widget key in backward-char '^[[D' forward-char '^[[C' backward-char '^[OD' forward-char '^[OC'; do
      zle -N nexus-move-$widget _nexus-move
      bindkey $key nexus-move-$widget
    done
  }
  _nexus-delete() { if (( REGION_ACTIVE )); then zle kill-region; else zle $1; fi }
  _nexus-backspace() { _nexus-delete backward-delete-char }
  _nexus-del() { _nexus-delete delete-char }
  zle -N _nexus-backspace
  zle -N _nexus-del
  bindkey '^?' _nexus-backspace '^[[3~' _nexus-del
fi
