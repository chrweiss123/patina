# Patina shell integration for fish: marks prompts, commands and their end
# (OSC 133) so the terminal can draw command blocks. It only prints escape
# sequences; it changes neither $status nor the look of your prompt.
# Safe to source more than once. Active only inside Patina (TERM_PROGRAM=patina).

status is-interactive; or return 0
test "$TERM_PROGRAM" = patina; or return 0
set -q __patina_integrated; and return 0
set -g __patina_integrated 1

function __patina_preexec --on-event fish_preexec
    printf '\e]133;C\a'
end

function __patina_postexec --on-event fish_postexec
    printf '\e]133;D;%s\a' $status
end

# Gives the original prompt the exit status of the last command back.
function __patina_status
    return $argv[1]
end

if functions -q fish_prompt
    functions -c fish_prompt __patina_original_prompt
    function fish_prompt
        set -l last_status $status
        printf '\e]133;A\a'
        __patina_status $last_status
        __patina_original_prompt
        printf '\e]133;B\a'
    end
end
