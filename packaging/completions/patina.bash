# SPDX-License-Identifier: GPL-3.0-or-later
# bash completion for patina (installed as /usr/share/bash-completion/completions/patina).
_patina() {
    local cur=${COMP_WORDS[COMP_CWORD]} prev=${COMP_WORDS[COMP_CWORD-1]} word
    COMPREPLY=()
    # After `--` of `patina run` comes the program: complete it as a command.
    for word in "${COMP_WORDS[@]:1:COMP_CWORD-1}"; do
        if [[ $word == -- && ${COMP_WORDS[1]} == run ]]; then
            COMPREPLY=($(compgen -c -- "$cur"))
            return
        fi
    done
    [[ $COMP_CWORD -gt 1 ]] && case ${COMP_WORDS[1]} in
        secret)
            [[ $COMP_CWORD -eq 2 ]] && COMPREPLY=($(compgen -W "get --help" -- "$cur"))
            return ;;
        run)
            [[ $prev == --env ]] && return
            COMPREPLY=($(compgen -W "--env --help" -- "$cur"))
            return ;;
        --plugin-tool)
            if [[ $COMP_CWORD -eq 2 ]]; then
                COMPREPLY=($(compgen -W "keygen fingerprint pack sign index verify --help" -- "$cur"))
            else
                COMPREPLY=($(compgen -f -- "$cur"))
            fi
            return ;;
        --check-policy)
            [[ $COMP_CWORD -eq 2 ]] && COMPREPLY=($(compgen -f -- "$cur"))
            return ;;
        --*) return ;;
    esac
    [[ $COMP_CWORD -eq 1 ]] && COMPREPLY=($(compgen -W "--toggle --new-instance --no-plugins --check-policy --check-config --first-start --plugin-tool --version -V --help -h secret run" -- "$cur"))
}
complete -F _patina patina
