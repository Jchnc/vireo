# The terminal starts zsh with this directory as ZDOTDIR to read its own files first. This reads the
# user's .zshenv in its place, and keeps the directory for the files that come after it.
# It also takes the word the terminal gave this shell to end the marks that carry text with, so that
# output of a program cannot pass for them, and keeps it out of the environment of what zsh starts.
typeset -g __vireo_nonce=${VIREO_MARK_NONCE-}
unset VIREO_MARK_NONCE
VIREO_ZSH_DIR=$ZDOTDIR
if [[ -n $VIREO_USER_ZDOTDIR ]]; then
    ZDOTDIR=$VIREO_USER_ZDOTDIR
else
    unset ZDOTDIR
fi
[[ -r ${ZDOTDIR:-$HOME}/.zshenv ]] && . "${ZDOTDIR:-$HOME}/.zshenv"
VIREO_USER_ZDOTDIR=${ZDOTDIR:-}
ZDOTDIR=$VIREO_ZSH_DIR
