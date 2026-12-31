#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Headless GUI check of a Patina binary under Xvfb (software drawing, no graphics card needed):
#   1. a plain start: the window shows, stays up, ends cleanly (close button and SIGTERM),
#      and nothing but the known EGL notice reaches stderr;
#   2. with a vault of 3.0 (format 1): Settings > Secrets offers "Take over the vault?", a wrong
#      password changes nothing, the right one takes over; the copy `vault.vor-3.1` equals the old
#      file, `vault2` is mode 600, the old file stays untouched, and the vault locks and opens.
#
#   scripts/gui-headless.sh BINARY [OLD_VAULT PASSWORD]
#
# Needs Xvfb, xdotool and ImageMagick (`import`); run it as a normal user, best in a throwaway
# container (see docs/building.md). Screenshots go to $SHOTS (default ./gui-shots); every
# run uses a temporary HOME that is removed at the end. The click coordinates assume the
# window size set below and the English interface. Exit status 0 = all checks passed.
set -uo pipefail

bin=$(readlink -f "${1:?usage: gui-headless.sh BINARY [OLD_VAULT PASSWORD]}")
old=${2:-}
pw=${3:-}
shots=$(mkdir -p "${SHOTS:-./gui-shots}" && cd "${SHOTS:-./gui-shots}" && pwd)
# A debug build needs a few seconds for 512 MiB of Argon2 (two to three per derivation).
slow=${SLOW:-12}
export DISPLAY=${DISPLAY:-:97}
fails=0
pid=
home=$(mktemp -d)
xpid=
cleanup() {
    [ -n "$pid" ] && kill -KILL "$pid" 2>/dev/null
    [ -n "$xpid" ] && kill "$xpid" 2>/dev/null
    rm -rf "$home" "$home.xvfb"
}
trap cleanup EXIT

check() { # check "text" command...
    local what=$1
    shift
    if "$@" >/dev/null 2>&1; then echo "ok    $what"; else echo "FAIL  $what"; fails=$((fails + 1)); fi
}
shot() { import -window root "$shots/$1.png"; }
click() { xdotool mousemove "$1" "$2" click 1; }
alive() { local s; s=$(ps -o stat= -p "$pid" 2>/dev/null); [ -n "$s" ] && [ "${s#Z}" = "$s" ]; }
gone() { ! alive; }

fresh_home() { # a new HOME; the marker keeps 3.1 from treating the data folder as one of 2.x
    rm -rf "$home"
    mkdir -p "$home/run" "$home/.config/patina" "$home/.local/share/patina/secrets" "$home/.local/state" "$home/.cache"
    chmod 700 "$home/run" "$home/.config/patina" "$home/.local/share/patina/secrets"
    printf 'Patina 3.0 started on these folders.\n' >"$home/.config/patina/format-3"
    chmod 600 "$home/.config/patina/format-3"
    : >"$home/stderr.log"
}
start() {
    HOME=$home XDG_CONFIG_HOME=$home/.config XDG_DATA_HOME=$home/.local/share \
        XDG_STATE_HOME=$home/.local/state XDG_CACHE_HOME=$home/.cache XDG_RUNTIME_DIR=$home/run \
        LANG=C.UTF-8 LC_ALL=C.UTF-8 setsid "$bin" >>"$home/stdout.log" 2>>"$home/stderr.log" &
    pid=$!
}
# Windows have no window manager here: size and focus them ourselves.
settle() {
    sleep 7
    local w
    w=$(xdotool search --name Patina | head -1)
    xdotool windowsize "$w" 1400 900
    xdotool windowfocus "$w"
    sleep 1
    click 700 500
}
type_text() { xdotool type --delay 40 -- "$1"; }

Xvfb "$DISPLAY" -screen 0 1600x1000x24 >"$home.xvfb" 2>&1 &
xpid=$!
sleep 2

echo "== 1. start, run 20 s, close"
fresh_home
start
sleep 20
check "Patina still running after 20 s" alive
shot 01-start
click 936 23 # the close button of the title bar
sleep 3
check "the close button ends Patina" gone
check "stderr holds only the EGL notice" bash -c "! grep -v '^libEGL warning' '$home/stderr.log' | grep ."
check "no panic in the log" bash -c "! grep -qi panic '$home/.local/state/patina/patina.log'"
check "state files are mode 600/700" bash -c "! find '$home/.local' '$home/.config' -type f ! -perm 600 | grep ."
start
sleep 8
check "second start works" alive
kill -TERM "$pid"
sleep 3
check "SIGTERM ends Patina" gone
check "the log says the session was saved" grep -q 'session is saved' "$home/.local/state/patina/patina.log"

if [ -n "$old" ]; then
    echo "== 2. take over the vault of 3.0"
    fresh_home
    s=$home/.local/share/patina/secrets
    cp "$old" "$s/vault"
    chmod 600 "$s/vault"
    start
    settle
    xdotool key ctrl+comma
    sleep 2
    click 190 620 # Security & privacy -> Secrets, where the question opens by itself
    sleep 2
    shot 02-takeover-dialog
    click 694 573
    type_text "wrong-password-$$"
    xdotool key Return
    sleep "$slow"
    shot 03-wrong-password
    check "a wrong password leaves the old file alone" cmp "$old" "$s/vault"
    check "no vault2 after a wrong password" test ! -e "$s/vault2"
    click 694 543
    xdotool key ctrl+a BackSpace
    type_text "$pw"
    xdotool key Return
    sleep "$slow"
    shot 04-recovery-code
    click 832 593 # Close (the code is not kept)
    sleep 1
    shot 05-vault-open
    check "the copy equals the old vault" cmp "$old" "$s/vault.vor-3.1"
    check "the old vault is untouched" cmp "$old" "$s/vault"
    check "vault2 exists, mode 600" test "$(stat -c %a "$s/vault2")" = 600
    check "the copy is mode 600" test "$(stat -c %a "$s/vault.vor-3.1")" = 600
    click 1250 158 # Lock
    sleep 2
    shot 06-locked
    click 585 356
    type_text "$pw"
    xdotool key Return
    sleep "$slow"
    shot 07-unlocked-again
    kill -TERM "$pid"
    sleep 3
    start
    settle
    xdotool key ctrl+comma
    sleep 2
    click 190 620
    sleep 2
    shot 08-after-restart
    kill -TERM "$pid"
    sleep 3
    check "nothing but the EGL notice on stderr" bash -c "! grep -v '^libEGL warning' '$home/stderr.log' | grep ."
fi

[ "$fails" = 0 ] && echo "all green" || echo "$fails check(s) failed; look at $shots"
exit $((fails > 0))
