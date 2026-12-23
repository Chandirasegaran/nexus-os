# Last: both wrap the keys bound above.
if (( NEXUS_ZSH_SUGGEST )) && [[ -r /usr/share/zsh-autosuggestions/zsh-autosuggestions.zsh ]]; then
  source /usr/share/zsh-autosuggestions/zsh-autosuggestions.zsh
  # Leave our arrow widgets unwrapped, so Right still takes the suggestion.
  ZSH_AUTOSUGGEST_IGNORE_WIDGETS+=('nexus-move-*')
fi
if (( NEXUS_ZSH_HIGHLIGHT )) && [[ -r /usr/share/zsh-syntax-highlighting/zsh-syntax-highlighting.zsh ]]; then
  source /usr/share/zsh-syntax-highlighting/zsh-syntax-highlighting.zsh
fi
