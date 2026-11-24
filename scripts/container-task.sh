#!/bin/sh
# Start one container task from the task JSON Zed has open.
#
#   scripts/container-task.sh integrations/rig-eval/tasks/chromium-surfaces-duplicate-started.json
#
# The run gets its own directory under `.tmp/container-flows/`, named from the
# task file and the moment it started: a second run of the same task is a second
# card, not an overwrite. `rig-eval task` writes `status.json` and `handoff/`
# there, and the jobs board is what watches it.
#
# The devshell is entered explicitly: a Zed task terminal is a login shell, and
# whether its direnv hook has run by the time the command starts is not something
# this script should depend on.
set -eu

if [ $# -ne 1 ]; then
    echo "usage: container-task.sh <task.json>" >&2
    exit 2
fi

task=$1
case "$task" in
    *.json) ;;
    *)
        echo "not a task JSON: $task" >&2
        echo "open one under integrations/rig-eval/tasks/ and run this again" >&2
        exit 2
        ;;
esac
if [ ! -f "$task" ]; then
    echo "no such task: $task" >&2
    exit 2
fi

case "$task" in
    /*) ;;
    *) task="$PWD/$task" ;;
esac

root=$(cd "$(dirname "$0")/.." && pwd)
name=$(basename "$task" .json)
out="$root/.tmp/container-flows/$name-$(date -u +%Y%m%dT%H%M%SZ)"

echo "task       $task"
echo "out        $out"
echo

# Build before use, so a task started from the editor never runs a stale runner.
direnv exec "$root" cargo build --quiet --manifest-path "$root/integrations/rig-eval/Cargo.toml"

exec direnv exec "$root" "$root/integrations/rig-eval/target/debug/rig-eval" task \
    --task "$task" --out "$out"
