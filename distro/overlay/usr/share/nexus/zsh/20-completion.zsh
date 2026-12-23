# Tab menu with descriptions, ignoring case and small typos.
if (( NEXUS_ZSH_COMPLETION )); then
  autoload -Uz compinit
  () {
    local cache=${XDG_CACHE_HOME:-$HOME/.cache}/zsh
    [[ -d $cache ]] || mkdir -p $cache
    compinit -i -d $cache/zcompdump
    zstyle ':completion:*' cache-path $cache
  }
  zstyle ':completion:*' menu select
  zstyle ':completion:*' completer _complete _match _approximate
  zstyle ':completion:*:approximate:*' max-errors 1 numeric
  zstyle ':completion:*' matcher-list 'm:{a-zA-Z}={A-Za-z}' 'r:|[._-]=* r:|=*'
  zstyle ':completion:*' group-name ''
  zstyle ':completion:*' verbose true
  zstyle ':completion:*:descriptions' format '%F{yellow}%d%f'
  zstyle ':completion:*:warnings' format '%F{red}no matches%f'
  zstyle ':completion:*' list-colors ${(s.:.)LS_COLORS}
  setopt complete_in_word
fi
