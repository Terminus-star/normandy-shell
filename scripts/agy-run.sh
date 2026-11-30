#!/usr/bin/env bash
# Run Gemini Neon (agy) on one task WITH tools, fenced by a per-task allowlist, and stream its progress.
#
# Run from the normandy-shell checkout:
#
#   bash scripts/agy-run.sh NAME PROMPT_FILE [--write DIR]... [--cmd "PREFIX"]...
#
#   NAME         short task name; files go to scratch/agy-tasks/NAME.{settings.json,jsonl,err,md}
#   PROMPT_FILE  the brief (plain text / Markdown)
#   --write DIR  a folder (relative to the checkout) Neon may create and edit files in; repeatable; none = read-only task
#   --cmd PREFIX an extra shell command prefix Neon may run, e.g. --cmd "cmake --build scratch/x"; repeatable
#   --read DIR   an extra folder outside the checkout Neon may read (e.g. /usr/lib/qt6/qml/org/kde); repeatable
#   --url DOMAIN a web domain Neon may read, e.g. --url ghostty.org; repeatable (none = no web)
#
# Always allowed: reading anything in the checkout, and the commands `cargo build`, `cargo test`, `cargo clippy`.
# Everything else (other commands, git, rm, writes elsewhere, network) is refused by agy itself. In headless mode a
# refusal ends the run, so grant what the task needs. Checked 2026-11-30 (scratch/agy-tool-test/): an unlisted command,
# and a write outside the granted folder, were both refused.
#
# Env: AGY_MODEL (default gemini-4-neon-high), AGY_TIMEOUT (default 1800s).
# Output: one progress line every 20 s while the answer grows (for the Monitor tool), then the answer in NAME.md.
# agy can stay alive after answering, so the script stops it once the final {"event":"result"} line is written.
set -eu

root=$PWD
[ -f "$root/Cargo.toml" ] && [ -d "$root/panel" ] || { echo "run this from the normandy-shell checkout" >&2; exit 2; }
[ $# -ge 2 ] || { sed -n '4,12p' "$0" >&2; exit 2; }
name=$1
prompt=$2
shift 2

grants=("read_file($root)" "command(cargo build)" "command(cargo test)" "command(cargo clippy)")
while [ $# -gt 0 ]; do
    case $1 in
        --write) grants+=("write_file($root/${2%/})"); shift 2 ;;
        --cmd) grants+=("command($2)"); shift 2 ;;
        --read) grants+=("read_file($(realpath -m "$2"))"); shift 2 ;;
        --url) grants+=("read_url($2)"); shift 2 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
done

out=scratch/agy-tasks
mkdir -p "$out"
settings=$out/$name.settings.json
# the allowlist, as JSON (jq quotes every grant safely)
printf '%s\n' "${grants[@]}" | jq -R . | jq -s '{permissions: {allow: .}}' > "$settings"
echo "allowlist: $(jq -c '.permissions.allow' "$settings")"

# A refused tool ends a headless run, so tell Neon its fences first: explore with its own file tools (they need only the read
# grant), and run only the granted command prefixes (no find/ls/grep in the shell: a prefix grant like `find` would allow -delete).
cmds=$(jq -r '.permissions.allow[] | select(startswith("command(")) | ltrimstr("command(") | rtrimstr(")")' "$settings" | paste -sd ',' | sed 's/,/, /g')
writes=$(jq -r '.permissions.allow[] | select(startswith("write_file(")) | ltrimstr("write_file(") | rtrimstr(")")' "$settings" | paste -sd ',' | sed 's/,/, /g')
preamble="RULES OF THIS RUN (enforced; breaking one ends the run with no answer): to list, read or search files use your built-in file tools only, never a shell command. The only shell commands you may run are: ${cmds}. You may create or edit files only under: ${writes:-nowhere (read-only task)}. Do not use git.

"
agy --model "${AGY_MODEL:-gemini-4-neon-high}" --output-format stream-json --print-timeout "${AGY_TIMEOUT:-1800s}" \
    --settings "$settings" -p "$preamble$(cat "$prompt")" > "$out/$name.jsonl" 2> "$out/$name.err" &
pid=$!
# stop agy with this script (Ctrl+C or a kill of the script), so it never outlives the run
trap 'kill "$pid" 2>/dev/null || true' EXIT

last=""
while kill -0 "$pid" 2>/dev/null && ! grep -q '"event":"result"' "$out/$name.jsonl" 2>/dev/null; do
    now="$name: $(( $(stat -c %s "$out/$name.jsonl") / 1024 )) KB streamed"
    [ "$now" != "$last" ] && echo "$now" && last=$now
    sleep 20
done
kill "$pid" 2>/dev/null || true

if grep -q '"event":"result"' "$out/$name.jsonl"; then
    tail -n 1 "$out/$name.jsonl" | jq -r '.result.response' > "$out/$name.md"
    echo "$name: done, answer in $out/$name.md"
else
    echo "$name: ended without an answer: $(head -c 300 "$out/$name.err")"
    exit 1
fi
