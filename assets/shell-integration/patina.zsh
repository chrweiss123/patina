# Patina shell integration for zsh: marks prompts, commands and their end
# (OSC 133) so the terminal can draw command blocks. It only prints escape
# sequences; it changes neither $? nor the look of your prompt.
# Safe to source more than once. Active only inside Patina (TERM_PROGRAM=patina).

[[ -o interactive ]] || return 0
[[ $TERM_PROGRAM == patina ]] || return 0
(( ${+__patina_integrated} )) && return 0
typeset -g __patina_integrated=1
typeset -g __patina_status=0
typeset -g __patina_ran=

# First precmd hook: remember the exit status of the command and pass it on.
__patina_pre() {
    __patina_status=$?
    return $__patina_status
}

# Last precmd hook: report the end of the command and make sure the prompt
# carries the marks (prompt frameworks rebuild PS1 on every prompt).
__patina_post() {
    if [[ -n $__patina_ran ]]; then
        printf '\e]133;D;%s\a' $__patina_status
        __patina_ran=
    fi
    if [[ $PS1 != *'133;A'* ]]; then
        PS1=$'%{\e]133;A\a%}'"$PS1"$'%{\e]133;B\a%}'
    fi
    return $__patina_status
}

__patina_preexec() {
    __patina_ran=1
    printf '\e]133;C\a'
}

autoload -Uz add-zsh-hook
add-zsh-hook preexec __patina_preexec
add-zsh-hook precmd __patina_post
# The first hook is put at the front by hand (add-zsh-hook appends).
precmd_functions=(__patina_pre ${precmd_functions:#__patina_pre})
