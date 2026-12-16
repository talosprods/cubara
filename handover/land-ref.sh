#!/bin/bash
# land-ref.sh <pr> <branch> <ci run>: land.sh without a worktree, for a branch nobody has checked out (git plumbing on
# origin/<branch>). Same rule: the head holds origin/main AND a commit with the same tree passed CI 5/5 (the run named here).
# UNDER=<CI head of the PR below>: main's tree must be that one's, then main is recorded without changing a byte.
# DRY=1 checks everything and stops before the first push. Stops at the first thing that is not so. bash 3.2.
set -u; G="git -C ${REPO:?set REPO to your clone}"; pr=$1; br=$2; run=$3; R=talosprods/cubara
die() { echo "STOP #$pr: $*"; exit 1; }
$G fetch -q origin || die fetch
[ "$(gh pr view $pr --repo $R --json headRefName --jq .headRefName)" = "$br" ] || die "PR is not $br"
bad=$(gh pr view $pr --repo $R --json title,body,commits --jq '.title, .body, (.commits[]|.messageHeadline,.messageBody)' | grep -oiE '(close[sd]?|fix(e[sd])?|resolve[sd]?):? +#[0-9]+' | sort -u | tr '\n' ' ')
[ -z "$bad" ] || [ "${CLOSES:-}" = "$bad" ] || die "this would close an issue: $bad(CLOSES=\"$bad\" if that is meant)"
C=$(gh run view $run --repo $R --json headSha --jq .headSha); T=$($G rev-parse "$C^{tree}") || die "no tree for $C"
[ "$(gh run view $run --repo $R --json headBranch --jq .headBranch)" = "$br" ] || die "run $run is not of $br"
ok=$(gh run view $run --repo $R --json jobs --jq '[.jobs[]|select(.conclusion=="success")]|length'); n=$(gh run view $run --repo $R --json jobs --jq '.jobs|length')
[ "$ok" = 5 ] && [ "$n" = 5 ] || die "CI $ok of $n green"
H=$($G rev-parse "origin/$br"); [ "$($G rev-parse "$H^{tree}")" = "$T" ] || die "the branch is not the tree CI passed"
if ! $G merge-base --is-ancestor origin/main "$H"; then
  [ -n "${UNDER:-}" ] && [ "$($G rev-parse "origin/main^{tree}")" = "$($G rev-parse "$UNDER^{tree}")" ] || die "main is not the tree of the PR under this one (${UNDER:-not named})"
  $G merge-base --is-ancestor "$UNDER" "$H" || die "$UNDER is not in this branch"
  [ -n "${DRY:-}" ] && { echo "#$pr ready: would record main in $br and merge (tree of ${C:0:7}, run $run)"; exit 0; }
  N=$(printf 'Merge main into %s: the PR under this one landed as a squash; no byte changes\n\nCo-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>\n' "$br" | $G commit-tree "$T" -p "$H" -p "$($G rev-parse origin/main)") || die commit
  $G push -q origin "${N}:refs/heads/${br}" 2>&1 | grep -i "error\|reject" && die push
  H=$N
fi
[ -n "${DRY:-}" ] && { echo "#$pr ready: merge ${H:0:7} (tree of ${C:0:7}, run $run)"; exit 0; }
if [ "$H" != "$C" ]; then gh pr comment $pr --repo $R --body "Merging \`${H:0:7}\`: it has main in it and exactly the tree of \`${C:0:7}\`, which passed all five checks (run $run)." > /dev/null || die comment; fi
for i in 1 2 3 4 5 6 7 8 9 10; do [ "$(gh pr view $pr --repo $R --json headRefOid,mergeable --jq '"\(.headRefOid) \(.mergeable)"')" = "$H MERGEABLE" ] && break; perl -e 'select(undef,undef,undef,4)'; done
gh pr merge $pr --repo $R --squash --match-head-commit $H || die "merge refused"
[ "$(gh pr view $pr --repo $R --json state --jq .state)" = MERGED ] || die "not MERGED"
$G fetch -q origin; [ "$($G rev-parse "origin/main^{tree}")" = "$T" ] || die "main's tree is not the one CI passed"
echo "#$pr MERGED as $($G rev-parse --short origin/main) (tree of ${C:0:7}, run $run)"
