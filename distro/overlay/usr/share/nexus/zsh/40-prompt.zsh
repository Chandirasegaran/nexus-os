# Folder, git branch and state (+ staged, * changed), failed exit code, and the
# time of slow commands. The branch name goes through psvar, so nothing in a
# repository's names is ever run or expanded.
if (( NEXUS_ZSH_PROMPT )); then
  zmodload zsh/datetime
  autoload -Uz add-zsh-hook
  _nexus_preexec() { _nexus_started=$EPOCHREALTIME }
  _nexus_precmd() {
    local out line branch= marks= took=
    integer s
    psvar=()
    if (( $+commands[git] )) && out=$(command git --no-optional-locks status --porcelain --branch 2>/dev/null); then
      for line in ${(f)out}; do
        case $line in
          '## No commits yet on '*) branch=${line#'## No commits yet on '} ;;
          '## '*) branch=${${line#'## '}%%...*} ;;
          '??'*) marks+='*' ;;
          *) [[ $line[1] != ' ' ]] && marks+='+'; [[ $line[2] != ' ' ]] && marks+='*' ;;
        esac
      done
      psvar[1]="$branch${${(M)marks:#*+*}:++}${${(M)marks:#*\**}:+*}"
    fi
    if [[ -n $_nexus_started ]]; then
      (( s = EPOCHREALTIME - _nexus_started ))   # whole seconds
      if (( s >= 60 )); then took="$(( s / 60 ))m $(( s % 60 ))s"
      elif (( s >= 3 )); then took="${s}s"
      fi
      psvar[2]=$took
      unset _nexus_started
    fi
  }
  add-zsh-hook preexec _nexus_preexec
  add-zsh-hook precmd _nexus_precmd
  PROMPT='%B%F{cyan}%~%f%b%(1V. %F{yellow}%1v%f.)%(2V. %F{blue}took %2v%f.)%(?.. %F{red}exit %?%f) %(!.#.>) '
  [[ -n $SSH_CONNECTION ]] && PROMPT="%F{green}%n@%m%f $PROMPT"
fi
