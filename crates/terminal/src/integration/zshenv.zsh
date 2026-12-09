# The terminal starts zsh with this directory as ZDOTDIR to read its own files first. This reads the
# user's .zshenv in its place, and keeps the directory for the files that come after it.
VIREO_ZSH_DIR=$ZDOTDIR
if [[ -n $VIREO_USER_ZDOTDIR ]]; then
    ZDOTDIR=$VIREO_USER_ZDOTDIR
else
    unset ZDOTDIR
fi
[[ -r ${ZDOTDIR:-$HOME}/.zshenv ]] && . "${ZDOTDIR:-$HOME}/.zshenv"
VIREO_USER_ZDOTDIR=${ZDOTDIR:-}
ZDOTDIR=$VIREO_ZSH_DIR
