typeset -gr __termfaro_history_nonce="$TERMFARO_SHELL_NONCE"
typeset +x __termfaro_history_nonce
unset TERMFARO_SHELL_NONCE
typeset -g __termfaro_integration_dir="$ZDOTDIR"
if [[ $TERMFARO_ORIGINAL_ZDOTDIR_SET == 1 ]]; then
  export ZDOTDIR="${TERMFARO_ORIGINAL_ZDOTDIR-}"
else
  unset ZDOTDIR
fi
unset TERMFARO_ORIGINAL_ZDOTDIR_SET TERMFARO_ORIGINAL_ZDOTDIR
[[ -r ${ZDOTDIR-$HOME}/.zshenv ]] && builtin source "${ZDOTDIR-$HOME}/.zshenv"
builtin source "$__termfaro_integration_dir/integration.zsh"
unset __termfaro_integration_dir
