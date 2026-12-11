# Reads the user's .zshrc in place of this one, then marks where each prompt, command and output
# start and how a command ended, for the terminal to show them as blocks. From here on zsh reads
# the user's own files again, .zlogin among them.
if [[ -n $VIREO_USER_ZDOTDIR ]]; then
    ZDOTDIR=$VIREO_USER_ZDOTDIR
else
    unset ZDOTDIR
fi
[[ -r ${ZDOTDIR:-$HOME}/.zshrc ]] && . "${ZDOTDIR:-$HOME}/.zshrc"
unset VIREO_ZSH_DIR VIREO_USER_ZDOTDIR

[[ -o interactive ]] || return 0
[[ -n $__vireo_integrated ]] && return 0
typeset -g __vireo_integrated=1
autoload -Uz add-zsh-hook

# What goes into a mark: a backslash, a semicolon and the characters below a space as \x and two
# hexadecimal digits, which keeps the text from ending the mark or splitting it.
__vireo_escape() {
    local s=${1//\/\\}
    s=${s//;/\x3b}
    s=${s//$'\n'/\x0a}
    s=${s//$'\r'/\x0d}
    s=${s//$'\t'/\x09}
    s=${s//$'\e'/\x1b}
    REPLY=$s
}

# The arrow of the minimal prompt, when the terminal can draw it and zsh can measure it.
case ${LC_ALL:-${LC_CTYPE:-$LANG}} in
    *[Uu][Tt][Ff]-8* | *[Uu][Tt][Ff]8*) __vireo_arrow='›' ;;
    *) __vireo_arrow='>' ;;
esac

__vireo_cwd=
__vireo_ran=

# The line was accepted and the command is about to run.
__vireo_preexec() {
    __vireo_ran=1
    __vireo_escape "$1"
    print -rn -- $'\e]133;C\a\e]633;E;'"$REPLY;$__vireo_nonce"$'\a'
}

# Runs before each prompt is drawn: reports the command that ended and puts the marks in the prompt.
__vireo_precmd() {
    local exit_code=$?
    if [[ -n $__vireo_ran ]]; then
        print -rn -- $'\e]133;D;'"$exit_code"$'\a'
        __vireo_ran=
    fi
    if [[ $PWD != $__vireo_cwd ]]; then
        __vireo_cwd=$PWD
        __vireo_escape "$PWD"
        print -rn -- $'\e]633;P;Cwd='"$REPLY;$__vireo_nonce"$'\a'
    fi
    if [[ $VIREO_PROMPT == shell ]]; then
        [[ $PS1 == *'133;A'* ]] || PS1=$'%{\e]133;A\a%}'"$PS1"$'%{\e]133;B\a%}'
    else
        PS1=$'%{\e]133;A\a%}'"$__vireo_arrow "$'%{\e]133;B\a%}'
        RPS1=
    fi
}

add-zsh-hook preexec __vireo_preexec
add-zsh-hook precmd __vireo_precmd
