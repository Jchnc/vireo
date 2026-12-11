# Marks where each prompt, command and output start and how a command ended, for the terminal to
# show them as blocks. The shell is started with this file in place of its own startup files, so
# they are read here first.

# The word the terminal gave this shell to end the marks that carry text with, so that output of a
# program cannot pass for them. It is kept out of the environment of what the shell starts.
__vireo_nonce=$VIREO_MARK_NONCE
unset VIREO_MARK_NONCE

if [ -n "$VIREO_BASH_LOGIN" ]; then
    [ -r /etc/profile ] && . /etc/profile
    if [ -r ~/.bash_profile ]; then
        . ~/.bash_profile
    elif [ -r ~/.bash_login ]; then
        . ~/.bash_login
    elif [ -r ~/.profile ]; then
        . ~/.profile
    fi
else
    [ -r /etc/bash.bashrc ] && . /etc/bash.bashrc
    [ -r ~/.bashrc ] && . ~/.bashrc
fi
unset VIREO_BASH_LOGIN

# Before bash 4.4 there is no way to tell when a command starts.
case $- in *i*) ;; *) return 0 2>/dev/null ;; esac
[ -n "$__vireo_integrated" ] && return 0
if [ "${BASH_VERSINFO[0]}" -lt 4 ] || { [ "${BASH_VERSINFO[0]}" -eq 4 ] && [ "${BASH_VERSINFO[1]}" -lt 4 ]; }; then
    return 0
fi
__vireo_integrated=1

# What goes into a mark: a backslash, a semicolon and the characters below a space as \x and two
# hexadecimal digits, which keeps the text from ending the mark or splitting it.
__vireo_escape() {
    local s=$1
    s=${s//\\/\\\\}
    s=${s//;/\\x3b}
    s=${s//$'\n'/\\x0a}
    s=${s//$'\r'/\\x0d}
    s=${s//$'\t'/\\x09}
    s=${s//$'\e'/\\x1b}
    REPLY=$s
}

# The arrow of the minimal prompt, when the terminal can draw it and bash can measure it.
case "${LC_ALL:-${LC_CTYPE:-$LANG}}" in
    *[Uu][Tt][Ff]-8* | *[Uu][Tt][Ff]8*) __vireo_arrow='›' ;;
    *) __vireo_arrow='>' ;;
esac

__vireo_history=
__vireo_cwd=

# Runs first, before the other prompt commands, to report the command that just ended.
__vireo_before() {
    local status=$?
    # The history line is its number, then the command. The number is unchanged when what was
    # entered did not go into the history, and the line is then one of an earlier command.
    local entry
    entry=$(HISTTIMEFORMAT= builtin history 1)
    if [[ $entry =~ ^[[:space:]]*([0-9]+)\*?[[:space:]]+(.*)$ ]] && [ "${BASH_REMATCH[1]}" != "$__vireo_history" ]; then
        __vireo_history=${BASH_REMATCH[1]}
        __vireo_escape "${BASH_REMATCH[2]}"
        printf '\e]633;E;%s;%s\a' "$REPLY" "$__vireo_nonce"
    fi
    # A prompt that no command ran at is not a command that ended, which the terminal knows.
    printf '\e]133;D;%s\a' "$status"
    if [ "$PWD" != "$__vireo_cwd" ]; then
        __vireo_cwd=$PWD
        __vireo_escape "$PWD"
        printf '\e]633;P;Cwd=%s;%s\a' "$REPLY" "$__vireo_nonce"
    fi
    return "$status"
}

# Runs last, after the prompt commands that may have rewritten the prompt, to put the marks in it.
__vireo_after() {
    local status=$?
    if [ "$VIREO_PROMPT" = shell ]; then
        case $PS1 in
            *'133;A'*) ;;
            *) PS1='\[\e]133;A\a\]'"$PS1"'\[\e]133;B\a\]' ;;
        esac
    else
        PS1='\[\e]133;A\a\]'"$__vireo_arrow "'\[\e]133;B\a\]'
    fi
    return "$status"
}

# The string printed once a line is read, before the command it holds runs, marks the output.
case $PS0 in
    *'133;C'*) ;;
    *) PS0=$PS0'\e]133;C\a' ;;
esac

if [[ "$(declare -p PROMPT_COMMAND 2>/dev/null)" == "declare -a"* ]]; then
    PROMPT_COMMAND=(__vireo_before "${PROMPT_COMMAND[@]}" __vireo_after)
else
    PROMPT_COMMAND="__vireo_before${PROMPT_COMMAND:+;$PROMPT_COMMAND};__vireo_after"
fi
