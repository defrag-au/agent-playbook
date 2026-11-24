#!/bin/sh
# Open the jobs board on this checkout's container runs.
#
#   scripts/jobs-board.sh
#
# The board is its own window, not a Zed panel: Zed's extension API has no UI to
# host one. Keep it open beside the editor; it re-reads the run directories every
# two seconds, so a task started from Zed appears without touching the board.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
board=${JOBS_BOARD:-"$root/../macroquad-kit/target/debug/jobs-board"}

if [ ! -x "$board" ]; then
    echo "no jobs board at $board" >&2
    echo "build it: (cd $root/../macroquad-kit && direnv exec . cargo build -p jobs-board)" >&2
    exit 2
fi

exec "$board" --root "$root/.tmp/container-flows" "$@"
