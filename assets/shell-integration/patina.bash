# Patina shell integration for bash: marks prompts, commands and their end
# (OSC 133) so the terminal can draw command blocks. It only prints escape
# sequences; it changes neither $? nor the look of your prompt.
# Safe to source more than once. Active only inside Patina (TERM_PROGRAM=patina).
# If you source your ~/.bashrc again later and it sets PROMPT_COMMAND, the marks stop
# until you open a new tab (or source this file again after unsetting __patina_integrated).

[ -n "${BASH_VERSION-}" ] || return 0
[ "${TERM_PROGRAM-}" = patina ] || return 0
case $- in *i*) ;; *) return 0 ;; esac
[ -z "${__patina_integrated-}" ] || return 0
# PS0 needs bash 4.4 and prompt expansion.
if ! { [ "${BASH_VERSINFO[0]}" -gt 4 ] || { [ "${BASH_VERSINFO[0]}" -eq 4 ] && [ "${BASH_VERSINFO[1]}" -ge 4 ]; }; }; then
    return 0
fi
shopt -q promptvars || return 0
__patina_integrated=1

__patina_status=0
__patina_ran=

# First entry of PROMPT_COMMAND: remember the exit status of the command, and hand
# it on unchanged to the entries that follow.
__patina_pre() {
    __patina_status=$?
    return "$__patina_status"
}

# Last entry: report the end of the command, and make sure the prompt carries the
# marks (prompt frameworks rebuild PS1 on every prompt).
__patina_post() {
    if [ -n "$__patina_ran" ]; then
        printf '\033]133;D;%s\007' "$__patina_status"
        __patina_ran=
    fi
    case $PS1 in
        *'133;A'*) ;;
        *) PS1='\[\e]133;A\a\]'"$PS1"'\[\e]133;B\a\]' ;;
    esac
    return "$__patina_status"
}

# Printed after a command line was accepted, before it runs. The expansion
# records that a command ran (a subshell could not) without printing anything.
case $PS0 in
    *'133;C'*) ;;
    *) PS0='\e]133;C;ran=${__patina_ran:=1}\a'"$PS0" ;;
esac

# Our entries go first and last. In the string form they are joined by line breaks,
# not semicolons: a value of yours that ends in `;`, `&` or a `# comment` stays valid.
# (Bash before 5.1 only reads the first element of an array PROMPT_COMMAND.)
if [[ "$(declare -p PROMPT_COMMAND 2>/dev/null)" == "declare -a"* ]]; then
    if [ "${BASH_VERSINFO[0]}" -gt 5 ] || { [ "${BASH_VERSINFO[0]}" -eq 5 ] && [ "${BASH_VERSINFO[1]}" -ge 1 ]; }; then
        PROMPT_COMMAND=(__patina_pre "${PROMPT_COMMAND[@]}" __patina_post)
    else
        PROMPT_COMMAND=("__patina_pre"$'\n'"${PROMPT_COMMAND[0]}"$'\n'"__patina_post")
    fi
else
    PROMPT_COMMAND="__patina_pre"$'\n'"${PROMPT_COMMAND:+$PROMPT_COMMAND$'\n'}__patina_post"
fi
