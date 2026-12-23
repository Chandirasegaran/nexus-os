# Ctrl+R history, Ctrl+T files, Alt+C folders.
if (( NEXUS_ZSH_FZF && $+commands[fzf] )) && [[ -t 0 ]]; then
  if (( $+commands[fdfind] )); then
    : ${FZF_DEFAULT_COMMAND:='fdfind --type f --hidden --exclude .git'}
    : ${FZF_CTRL_T_COMMAND:=$FZF_DEFAULT_COMMAND}
    : ${FZF_ALT_C_COMMAND:='fdfind --type d --hidden --exclude .git'}
    export FZF_DEFAULT_COMMAND
  fi
  source <(fzf --zsh)
fi

# "z name" jumps to a folder you use often.
if (( NEXUS_ZSH_ZOXIDE && $+commands[zoxide] )); then
  eval "$(zoxide init zsh)"
fi

# eza and bat, only for what a person types at the prompt. Options they do not
# share with ls and cat, pipes and redirects go to the original programs.
# Scripts never see these functions.
if (( NEXUS_ZSH_LISTING )); then
  if (( $+commands[eza] )); then
    ls() {
      if [[ -t 1 ]] && (( ${#${(M)@:#-*}} == ${#${(M)@:#-[la1h]##}} )); then
        command eza --group-directories-first "${@//#-h/--header}"
      else
        command ls "$@"
      fi
    }
  fi
  if (( $+commands[batcat] )); then
    bat() { command batcat "$@" }
    cat() {
      if [[ -t 0 && -t 1 ]] && (( $# && ! ${#${(M)@:#-*}} )); then
        command batcat --paging=never --style=plain "$@"
      else
        command cat "$@"
      fi
    }
  fi
  (( $+commands[fdfind] )) && alias fd=fdfind
fi

# Unknown command: say which package has it.
(( NEXUS_ZSH_NOTFOUND )) && [[ -r /etc/zsh_command_not_found ]] && source /etc/zsh_command_not_found

# The small logo when the window is narrow. Own arguments are left alone.
if (( $+commands[fastfetch] )); then
  fastfetch() {
    if (( $# == 0 && COLUMNS < 84 )); then
      command fastfetch --logo /usr/share/nexus/fastfetch/logo-small.txt
    else
      command fastfetch "$@"
    fi
  }
fi
