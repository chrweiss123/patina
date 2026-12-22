# Patina shell integration for bash: marks prompts, commands and their end
# (OSC 133) so the terminal can draw command blocks. It only prints escape
# sequences; it changes neither $? nor the look of your prompt.
# Active only inside Patina (TERM_PROGRAM=patina). Safe to source more than once:
# a second run puts its hooks in place again without doubling them.
# With bash 5.1 or newer the marks also survive a `source ~/.bashrc` that sets PS1,
# PS0 and PROMPT_COMMAND anew (as long as it sets PROMPT_COMMAND as a string, not as a
# new array). With older versions they stop then until you open a new tab or source
# this file again.

[ -n "${BASH_VERSION-}" ] || return 0
[ "${TERM_PROGRAM-}" = patina ] || return 0
case $- in *i*) ;; *) return 0 ;; esac
# PS0 needs bash 4.4 and prompt expansion.
if ! { [ "${BASH_VERSINFO[0]}" -gt 4 ] || { [ "${BASH_VERSINFO[0]}" -eq 4 ] && [ "${BASH_VERSINFO[1]}" -ge 4 ]; }; }; then
    return 0
fi
shopt -q promptvars || return 0

# Kept when this file is sourced again (a command may be running it right now).
__patina_status=${__patina_status-0}
__patina_ran=${__patina_ran-}

# Bash 5.1 and newer run every entry of an array PROMPT_COMMAND with the exit status
# of the command, so one entry at the end is enough; older versions need a first
# entry that remembers the status.
if [ "${BASH_VERSINFO[0]}" -gt 5 ] || { [ "${BASH_VERSINFO[0]}" -eq 5 ] && [ "${BASH_VERSINFO[1]}" -ge 1 ]; }; then
    __patina_array=1
else
    __patina_array=
fi

# First entry of PROMPT_COMMAND (before bash 5.1): remember the exit status of the
# command, and hand it on unchanged to the entries that follow.
__patina_pre() {
    __patina_status=$?
    return "$__patina_status"
}

# PS0 is printed after a command line was accepted, before it runs. The expansion
# records that a command ran (a subshell could not) without printing anything.
__patina_ps0() {
    case $PS0 in
        *'133;C'*) ;;
        *) PS0='\e]133;C;ran=${__patina_ran:=1}\a'"$PS0" ;;
    esac
}

# Last entry: report the end of the command, and make sure the prompts carry the
# marks (prompt frameworks rebuild PS1 on every prompt, and a `source ~/.bashrc`
# sets PS1 and PS0 anew).
__patina_post() {
    local status=$?
    if [ -n "$__patina_array" ]; then
        __patina_status=$status
    fi
    if [ -n "$__patina_ran" ]; then
        printf '\033]133;D;%s\007' "$__patina_status"
        __patina_ran=
    fi
    case $PS1 in
        *'133;A'*) ;;
        *) PS1='\[\e]133;A\a\]'"$PS1"'\[\e]133;B\a\]' ;;
    esac
    __patina_ps0
    return "$__patina_status"
}

__patina_ps0

if [ -n "$__patina_array" ]; then
    # The entry goes last, after an earlier run's entries are taken out, and never at
    # index 0: a `PROMPT_COMMAND=...` of yours sets only that one and leaves it in place.
    __patina_last=0
    for __patina_i in "${!PROMPT_COMMAND[@]}"; do
        case ${PROMPT_COMMAND[__patina_i]} in
            __patina_pre | __patina_post) unset 'PROMPT_COMMAND[__patina_i]' ;;
            *) __patina_last=$__patina_i ;;
        esac
    done
    PROMPT_COMMAND[__patina_last + 1]=__patina_post
    unset __patina_i __patina_last
else
    # Our entries go first and last, joined by line breaks rather than semicolons: a
    # value of yours that ends in `;`, `&` or a `# comment` stays valid. An earlier
    # run's entries are taken out first. (Bash before 5.1 only reads the first element
    # of an array PROMPT_COMMAND.)
    __patina_pc=${PROMPT_COMMAND-}
    __patina_pc=${__patina_pc#__patina_pre$'\n'}
    __patina_pc=${__patina_pc%__patina_post}
    __patina_pc=${__patina_pc%$'\n'}
    if [[ "$(declare -p PROMPT_COMMAND 2>/dev/null)" == "declare -a"* ]]; then
        PROMPT_COMMAND=("__patina_pre"$'\n'"${__patina_pc:+$__patina_pc$'\n'}__patina_post")
    else
        PROMPT_COMMAND="__patina_pre"$'\n'"${__patina_pc:+$__patina_pc$'\n'}__patina_post"
    fi
    unset __patina_pc
fi
