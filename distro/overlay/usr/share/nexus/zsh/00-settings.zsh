# NexusOS zsh. Each feature has a switch: set it to 0 in /etc/nexus/zsh.conf
# (everyone) or ~/.config/nexus/zsh.conf (one user). Those two files are read
# here, before the features load. Your own ~/.zshrc runs after all of this and
# always wins.
[[ -r /etc/nexus/zsh.conf ]] && source /etc/nexus/zsh.conf
[[ -r ${XDG_CONFIG_HOME:-$HOME/.config}/nexus/zsh.conf ]] && source ${XDG_CONFIG_HOME:-$HOME/.config}/nexus/zsh.conf
: ${NEXUS_ZSH_HISTORY:=1} ${NEXUS_ZSH_COMPLETION:=1} ${NEXUS_ZSH_KEYS:=1} ${NEXUS_ZSH_PROMPT:=1}
: ${NEXUS_ZSH_FZF:=1} ${NEXUS_ZSH_ZOXIDE:=1} ${NEXUS_ZSH_LISTING:=1} ${NEXUS_ZSH_NOTFOUND:=1}
: ${NEXUS_ZSH_SUGGEST:=1} ${NEXUS_ZSH_HIGHLIGHT:=1}
