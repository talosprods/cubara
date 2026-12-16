#!/bin/bash
# record.sh <branch> <CI head whose tree main has now> [local commit]: records main in a branch without changing a byte, pushes.
set -u
cd ${REPO:?set REPO to your clone}; git fetch -q origin
BR=$1; U=$2; H=$(git rev-parse "${3:-origin/$BR}"); M=$(git rev-parse origin/main)
git merge-base --is-ancestor "origin/$BR" "$H" || { echo "STOP: not on top of the pushed branch"; exit 1; }
if git merge-base --is-ancestor "$M" "$H"; then N=$H; else
[ "$(git rev-parse "$M^{tree}")" = "$(git rev-parse "$U^{tree}")" ] || { echo "STOP: main is not the tree of $U"; exit 1; }
git merge-base --is-ancestor "$U" "$H" || { echo "STOP: $U not in the branch"; exit 1; }
N=$(printf 'Merge main into %s: the PRs under this one landed as squashes; no byte changes\n\nCo-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>\n' "$BR" | git commit-tree "$H^{tree}" -p "$H" -p "$M"); fi
git push -q origin "${N}:refs/heads/${BR}" || { echo "STOP: push"; exit 1; }
echo "pushed ${N:0:7} (on ${H:0:7}), same tree: $([ "$(git rev-parse "$N^{tree}")" = "$(git rev-parse "$H^{tree}")" ] && echo yes || echo NO)"
