# Marks where each prompt, command and output start and how a command ended, for the terminal to
# show them as blocks. It runs after the configuration, so it wraps the prompt that set up.

if set -q __vireo_integrated
    return
end
set -g __vireo_integrated 1
set -g __vireo_ran
set -g __vireo_cwd

# The word the terminal gave this shell to end the marks that carry text with, so that output of a
# program cannot pass for them. It is kept out of the environment of what the shell starts.
set -g __vireo_nonce $VIREO_MARK_NONCE
set -e VIREO_MARK_NONCE

if functions -q fish_prompt
    functions -c fish_prompt __vireo_original_prompt
else
    function __vireo_original_prompt
    end
end

# What goes into a mark: a backslash, a semicolon and the characters below a space as \x and two
# hexadecimal digits, which keeps the text from ending the mark or splitting it.
function __vireo_escape
    string replace -a '\' '\\' -- $argv[1] \
        | string replace -a ';' '\x3b' \
        | string replace -a \n '\x0a' \
        | string replace -a \r '\x0d' \
        | string replace -a \t '\x09' \
        | string replace -a \e '\x1b'
end

function __vireo_preexec --on-event fish_preexec
    set -g __vireo_ran 1
    printf '\e]133;C\a\e]633;E;%s;%s\a' (__vireo_escape "$argv[1]") $__vireo_nonce
end

function fish_prompt
    set -l last_status $status
    if test -n "$__vireo_ran"
        printf '\e]133;D;%s\a' $last_status
        set -g __vireo_ran
    end
    if test "$PWD" != "$__vireo_cwd"
        set -g __vireo_cwd $PWD
        printf '\e]633;P;Cwd=%s;%s\a' (__vireo_escape "$PWD") $__vireo_nonce
    end
    printf '\e]133;A\a'
    if test "$VIREO_PROMPT" = shell
        __vireo_original_prompt
    else
        switch "$LC_ALL$LC_CTYPE$LANG"
            case '*UTF-8*' '*utf-8*' '*UTF8*' '*utf8*'
                printf '› '
            case '*'
                printf '> '
        end
    end
    printf '\e]133;B\a'
end

if test "$VIREO_PROMPT" != shell
    function fish_right_prompt
    end
    function fish_mode_prompt
    end
end
