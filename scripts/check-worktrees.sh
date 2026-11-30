#!/usr/bin/env bash
# check-worktrees.sh REPO_DIR [BASE_BRANCH]
#
# READ-ONLY report on every linked git worktree of REPO_DIR: is it safe to delete?
# It changes nothing (no checkout, no prune, no remove). For each worktree it prints:
#   dirty    - number of uncommitted changes there (modified, staged OR untracked files).
#              Anything above 0 is work that deleting the folder would lose.
#   ahead    - commits on the worktree's branch that are not ancestors of BASE_BRANCH.
#   unmerged - of those, how many are NOT patch-equivalent to a commit already in BASE_BRANCH
#              (`git cherry`). A branch can be "ahead" yet fully merged by rebase/squash/
#              cherry-pick; only "unmerged" commits are real unmerged work.
#   remote   - whether the branch tip is contained in some remote-tracking branch (pushed).
#   locked   - git marks the worktree as locked (something asked git not to prune it).
#   VERDICT  - SAFE (clean and nothing unmerged), CHECK (clean but has unmerged commits, or
#              detached HEAD) or KEEP (dirty).
#
# Usage example:
#   scripts/check-worktrees.sh ~/Projects/normandy-shell master

set -u

repo=${1:?usage: check-worktrees.sh REPO_DIR [BASE_BRANCH]}
base=${2:-master}

if ! git -C "$repo" rev-parse --verify --quiet "$base" >/dev/null; then
    echo "base branch '$base' not found in $repo" >&2
    exit 1
fi

printf '%-62s %-5s %-6s %-9s %-7s %-6s %s\n' WORKTREE dirty ahead unmerged remote locked VERDICT

path=""
branch=""
locked="no"

report() {
    # Called once per worktree with $path, $branch, $locked set. Skips the main checkout.
    [ -z "$path" ] && return
    [ "$path" = "$(git -C "$repo" rev-parse --show-toplevel)" ] && return

    local dirty ahead unmerged remote verdict name
    name=${path#"$repo"/}
    dirty=$(git -C "$path" status --porcelain 2>/dev/null | wc -l)

    if [ -z "$branch" ]; then
        ahead="?"; unmerged="?"; remote="?"; verdict="CHECK(detached)"
    else
        ahead=$(git -C "$repo" rev-list --count "$base..$branch" 2>/dev/null)
        unmerged=$(git -C "$repo" cherry "$base" "$branch" 2>/dev/null | grep -c '^+')
        if [ -n "$(git -C "$repo" branch -r --contains "$branch" 2>/dev/null)" ]; then
            remote="yes"
        else
            remote="no"
        fi
        if [ "$dirty" -gt 0 ]; then
            verdict="KEEP"
        elif [ "$unmerged" -gt 0 ]; then
            verdict="CHECK"
        else
            verdict="SAFE"
        fi
    fi
    printf '%-62s %-5s %-6s %-9s %-7s %-6s %s\n' "$name" "$dirty" "$ahead" "$unmerged" "$remote" "$locked" "$verdict"
}

# `git worktree list --porcelain` prints blocks separated by blank lines:
#   worktree <path> / HEAD <sha> / branch refs/heads/<name> (or "detached") / [locked ...]
while IFS= read -r line; do
    case "$line" in
        "worktree "*) path=${line#worktree }; branch=""; locked="no" ;;
        "branch "*)   branch=${line#branch refs/heads/} ;;
        "locked"*)    locked="yes" ;;
        "")           report; path=""; branch=""; locked="no" ;;
    esac
done < <(git -C "$repo" worktree list --porcelain; echo)
