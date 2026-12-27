# What Cargo starts in place of the program that Lenz debugs: it says which program was built, waits for the debugger, and
# becomes the program.
unset LENZ_RUNNER_NAMES ${LENZ_RUNNER_NAMES}
d=${0%/*}
# Only the first program of a run is debugged, and none begins after Stop.
mkdir "$d/first" 2>/dev/null || { [ -e "$d/stopped" ] && exit 1; exec "$@"; }
case $1 in /*) p=$1;; *) p=$PWD/$1;; esac
shift
# Written aside first: Lenz sees all of it or nothing.
mkfifo -m 600 "$d/go" && printf '%s' "$p" > "$d/new" && mv "$d/new" "$d/program" || exit 1
# Lenz answers with `set -- <launcher> "$p" "$@"`. The shell of macOS reads no pipe with `.`.
answer=$(cat "$d/go") && [ "$answer" ] || exit 1
eval "$answer"
# For another terminal LLDB's launcher clears the tab, and with it what Cargo said.
case $TERM in xterm*) export TERM=screen-256color;; esac
exec "$@"
