#!/usr/bin/env bash
set -eu -o pipefail

# A history for writing the same commit-graph layers with `git commit-graph write --reachable --split` and with
# `gix_commitgraph::write::split()`. It has what the format keeps apart:
# - `merge` has two parents, and `octopus` four, of which the last three go to the EDGE chunk.
# - `past` is a child of `future` but dated long before it, so that its corrected commit date is too far past its own
#   date for the GDA2 chunk, and its offset goes to the GDO2 chunk. So do those of the commits made on `main` later.
# - `far` is dated after 2^32 seconds, which takes the two date bits that share a word with the topological level.
# - The annotated tag `annotated` names a commit only once it's peeled.
git init -q
git checkout -q -b main
git commit -q --allow-empty -m first
git commit -q --allow-empty -m second
git branch side
git commit -q --allow-empty -m third
git checkout -q side
git commit -q --allow-empty -m side
git checkout -q main
git merge -q --no-ff -m merge side
git branch octopus "$(git commit-tree -m octopus -p main -p side -p main~1 -p main~2 'main^{tree}')"
git tag -a -m annotated annotated main~1
GIT_COMMITTER_DATE='@4000000000 +0000' git commit -q --allow-empty -m future
GIT_COMMITTER_DATE='@1000 +0000' git commit -q --allow-empty -m past
GIT_COMMITTER_DATE='@8589934592 +0000' git commit -q --allow-empty -m far
