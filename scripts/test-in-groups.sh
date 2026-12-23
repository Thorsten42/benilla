#!/usr/bin/env bash
# A cargo runner that runs the app's own test program in groups of 400 tests, a process for each
# group: in one process its memory grows with the tests, past 16 GB over all of them. Every other
# program runs as it is. From the repository's root:
#
#   CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER=$PWD/scripts/test-in-groups.sh cargo test --workspace
#
# cargo calls it with the program and the arguments that follow `--`.
set -u
GROUP=400

program=$1
shift
case ${program##*/} in
    benilla_app-*) ;;
    *) exec "$program" "$@" ;;
esac

mapfile -t tests < <("$program" --list --format terse "$@" | sed -n 's/: test$//p')
if ((${#tests[@]} == 0)); then
    exec "$program" "$@"
fi
status=0
for ((at = 0; at < ${#tests[@]}; at += GROUP)); do
    "$program" --exact "${tests[@]:at:GROUP}" "$@" || status=$?
done
exit "$status"
