#!/bin/sh
# The docs guardrails of AA-SSDLC, run by the Docs workflow and by hand:
#   sh tools/docs-check/guardrails.sh [BASE]     (BASE defaults to origin/main)
# 1. the agent guide fits its word budget (CLAUDE.md; AGENTS.md is a symlink to it);
# 2. no page is over 2,400 words, about a 10-minute read, except the ones listed in
#    tools/docs-check/long-pages.txt, which wait for their split; a listed page that is short now fails until its
#    line goes. Vendored skills, release notes, licences and third-party texts are not counted;
# 3. the pages this change adds or edits pass the plain-language check, paragraph by
#    paragraph. A paragraph moved verbatim is skipped, so an untouched page never fails.
set -eu
cd "$(git rev-parse --show-toplevel)"
base="${1:-origin/main}"
skills=.agents/skills

node "$skills/aa-context-budget/scripts/context-budget.mjs" --strict CLAUDE.md

listed=tools/docs-check/long-pages.txt
long=$(git ls-files '*.md' |
  grep -Ev '^\.(agents/skills|claude|goose|kiro|opencode)/|node_modules|(^|/)(CHANGELOG|LICEN[CS]E)|^third-party' |
  while read -r f; do
    n=$(wc -w < "$f" | tr -d ' ')
    if [ "$n" -gt 2400 ]; then
      grep -qxF "$f" "$listed" || echo "$f: $n words, over 2,400: split it"
    elif grep -qxF "$f" "$listed"; then
      echo "$f: $n words, no longer long: remove its line from $listed"
    fi
  done)
if [ -n "$long" ]; then
  printf '%s\n' "$long" >&2
  exit 1
fi

# Not prose of ours: vendored skills, generated or copied pages, release notes, licences.
changed=$(git diff --name-only --diff-filter=AMR "$base" -- '*.md' |
  grep -Ev '^(\.agents/skills|\.claude|\.goose|\.kiro|\.opencode)/|node_modules|^CHANGELOG\.md$|^third-party|^docs/\.vitepress/|^docs/reference/crds/' || true)
if [ -z "$changed" ]; then
  echo "prose-check: no changed page"
  exit 0
fi
# shellcheck disable=SC2086
node "$skills/aa-plain-language/scripts/prose-check.mjs" --strict --diff "$base" $changed
