# Shared between tabs, no repeats, lines starting with a space are not saved.
if (( NEXUS_ZSH_HISTORY )); then
  HISTFILE=${HISTFILE:-$HOME/.zsh_history}
  HISTSIZE=50000 SAVEHIST=50000
  setopt share_history hist_ignore_all_dups hist_save_no_dups hist_ignore_space hist_reduce_blanks
fi
