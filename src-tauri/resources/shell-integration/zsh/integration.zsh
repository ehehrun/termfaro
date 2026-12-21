typeset -g __termfaro_history_active=0

__termfaro_history_preexec() {
  (( __termfaro_history_active )) || return
  [[ -n $1 ]] || return
  [[ -o histignorespace && $1 == ' '* ]] && return
  emulate -L zsh
  local LC_ALL=C
  local command=$1 byte code hex escaped=''
  (( ${#command} <= 32768 )) || return
  for byte in "${(@s::)command}"; do
    builtin printf -v code '%d' "'$byte"
    if (( code <= 32 || code == 59 || code >= 127 )); then
      builtin printf -v hex '\\x%02x' "$code"
      escaped+=$hex
    elif [[ $byte == '\' ]]; then
      escaped+='\\'
    else
      escaped+=$byte
    fi
  done
  builtin printf '\e]633;E;%s;%s\a' "$escaped" "$__termfaro_history_nonce"
}

__termfaro_history_ready() {
  emulate -L zsh
  if (( ${preexec_functions[(Ie)__termfaro_history_preexec]} )); then
    __termfaro_history_active=1
    builtin printf '\e]633;P;TermfaroHistory=1;%s\a' "$__termfaro_history_nonce"
  fi
  precmd_functions=("${(@)precmd_functions:#__termfaro_history_ready}")
  unfunction __termfaro_history_ready
}

typeset -ga preexec_functions precmd_functions
if (( ! ${preexec_functions[(Ie)__termfaro_history_preexec]} )); then
  preexec_functions+=(__termfaro_history_preexec)
fi
precmd_functions+=(__termfaro_history_ready)
