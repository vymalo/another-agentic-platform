#!/usr/bin/env bash
# Publish one chart of a release to an OCI registry and print its digest, for release.yml to sign:
#
#   bash tools/release/push-chart.sh <package.tgz> <registry/path> <chart name> <version>
#
# A published version is never pushed over: it must hold this package's values.yaml, and its digest is printed.
#
# `helm push` stores the manifest and then tags it, and GHCR may not yet see what it has just stored (run 51015013538). That one
# failure is retried, after asking the registry again whether the version is published; any other stops at once.
# Only the digest goes to stdout.
set -euo pipefail

tgz=$1 repo=$2 name=$3 version=$4
ref="oci://$repo/$name"
img="$repo/$name"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
waits=(4 8 16 32) # seconds, so five tries in about a minute

fail() { echo "::error::$1" >&2; exit 1; }
digest_in() { sed -n 's/^Digest: \(sha256:[0-9a-f]\{64\}\)$/\1/p' "$1" | head -1; }

digest=""
# Sets `digest` when the version is published with this release's values, leaves it empty when it is not published.
look_up() {
  if helm show chart "$ref" --version "$version" > "$work/show.log" 2>&1; then
    digest=$(digest_in "$work/show.log")
    [ -n "$digest" ] || fail "$img:$version is published but helm printed no digest for it: $(cat "$work/show.log")"
    helm pull "$ref" --version "$version" --destination "$work" >&2
    if ! cmp -s <(tar -xOzf "$work/$name-$version.tgz" "$name/values.yaml") <(tar -xOzf "$tgz" "$name/values.yaml"); then
      fail "$img:$version is published with other values than this release's: a published chart is never replaced"
    fi
    echo "$img:$version is published ($digest) with the same values: signing it again, not pushing" >&2
  elif ! grep -q 'not found' "$work/show.log"; then
    fail "cannot tell whether $img:$version is published (helm failed for a reason that is not 'not found'): $(cat "$work/show.log")"
  fi
}

for try in 1 2 3 4 5; do
  look_up
  [ -z "$digest" ] || break
  status=0
  helm push "$tgz" "oci://$repo" > "$work/push.log" 2>&1 || status=$?
  cat "$work/push.log" >&2
  if [ "$status" -eq 0 ]; then
    digest=$(digest_in "$work/push.log")
    [ -n "$digest" ] || fail "helm push printed no digest; nothing to sign"
    break
  fi
  grep -Eqx 'Error: failed to perform "Tag" on destination: sha256:[0-9a-f]{64}: not found' "$work/push.log" || exit "$status"
  [ "$try" -lt 5 ] || fail "$img:$version is still not tagged after 5 tries: the registry does not see the manifest it stored; nothing is signed"
  echo "the registry does not see the pushed manifest yet (try $try of 5): waiting ${waits[try - 1]} s" >&2
  sleep "${waits[try - 1]}"
done
echo "$digest"
