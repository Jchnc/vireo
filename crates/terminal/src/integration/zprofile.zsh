# Reads the user's .zprofile in place of this one; see .zshenv.
if [[ -n $VIREO_USER_ZDOTDIR ]]; then
    ZDOTDIR=$VIREO_USER_ZDOTDIR
else
    unset ZDOTDIR
fi
[[ -r ${ZDOTDIR:-$HOME}/.zprofile ]] && . "${ZDOTDIR:-$HOME}/.zprofile"
ZDOTDIR=$VIREO_ZSH_DIR
