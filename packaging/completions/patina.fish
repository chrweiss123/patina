# SPDX-License-Identifier: GPL-3.0-or-later
# fish completion for patina (installed as /usr/share/fish/vendor_completions.d/patina.fish).
set --local first '__fish_is_first_token'
complete -c patina -f
complete -c patina -n $first -l toggle -d 'show or hide the dropdown window'
complete -c patina -n $first -l new-instance -d 'start a Patina of its own instead'
complete -c patina -n $first -l no-plugins -d 'start a Patina of its own without plugins (safe mode)'
complete -c patina -n $first -l check-policy -r -F -d 'check the system policy (or a draft file)'
complete -c patina -n $first -l check-config -d 'read your settings, lists and plugins and print any problem'
complete -c patina -n $first -l first-start -d 'rename the folders of an earlier Patina'
complete -c patina -n $first -l plugin-tool -d 'make keys, pack and sign plugins, build and check plugin repositories'
complete -c patina -n $first -l version -s V -d 'print the version'
complete -c patina -n $first -l help -s h -d 'print this help'
complete -c patina -n '__fish_use_subcommand; and not __fish_seen_argument --long plugin-tool' -a secret -d 'print a secret of the running Patina'
complete -c patina -n '__fish_use_subcommand; and not __fish_seen_argument --long plugin-tool' -a run -d 'start a program with secrets in its environment'
complete -c patina -n '__fish_seen_subcommand_from secret; and not __fish_seen_subcommand_from get' -a get -d 'print the value of a secret'
complete -c patina -n '__fish_seen_subcommand_from run; and not contains -- -- (commandline -opc)' -l env -x -d 'VAR=secret:NAME'
complete -c patina -n '__fish_seen_subcommand_from run; and contains -- -- (commandline -opc)' -a '(__fish_complete_command)'
complete -c patina -n '__fish_seen_argument --long plugin-tool; and not __fish_seen_subcommand_from keygen fingerprint pack sign index verify' -a 'keygen fingerprint pack sign index verify'
complete -c patina -n '__fish_seen_argument --long plugin-tool; and __fish_seen_subcommand_from pack sign index verify fingerprint keygen' -F
