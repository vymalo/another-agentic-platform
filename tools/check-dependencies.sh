#!/bin/sh
# The dependency gates of the workspace (K5, §48a): TLS is rustls on aws-lc-rs (draft AD of the post-quantum epic: its default groups
# list the hybrid X25519MLKEM768 first), `ring` is nowhere, and nothing else brings a second TLS stack or a second HTTP client into
# the lock file. Needs `cargo`. In CI (operator.yml, job `dependencies`) with --locked; here
# offline is fine:
#
#   CARGO_FLAGS=--offline sh tools/check-dependencies.sh
#   CARGO_FLAGS=--offline BASE_REF=origin/main ALLOW_NEW_PACKAGES="a-package another" sh tools/check-dependencies.sh   # gate 5, local
#
# 1. rustls has exactly the features aws-lc-rs, aws_lc_rs, log, logging, std, tls12: never ring, never prefer-post-quantum (obsolete).
# 2. `ring` is not in the graph (deny.toml bans it too), and aws-lc-rs is the provider of rustls.
# 3. No native-tls and no openssl-sys.
# 4. One reqwest, 0.13 (`rustls-no-provider`: the process default, aws-lc-rs).
# 5. (opt-in, local use: only when BASE_REF is given; NOT run in CI, where a standing list of packages would fail every later pull
#    request) the lock file gains no package beyond those in ALLOW_NEW_PACKAGES, compared with the merge base of BASE_REF and HEAD.
#
# A gate that says "absent" accepts exactly one outcome: `cargo tree -i <name>` exiting 101 with the error line
# "package ID specification `<name>` did not match any packages" (verified 2026-11-15 on cargo 1.94 here: that is what it prints and
# returns for a package that is not in the graph). Any other failure (a --locked refusal, a bad flag, a package the command cannot
# find) is a failure of the gate, never a pass. The same message answers a misspelt name, so each "absent" gate also names a package
# it must find (the positive controls below) to show the command works on this graph, and the function `absent` itself is run on
# a package that IS in the graph (`aws-lc-rs`: it must answer "present") and on a name that is surely not (it must answer "absent"), so
# that in this very run it is shown to detect both.
#
# What remains: the script cannot know that a name it asks about is spelt as crates.io spells it. A misspelt name in an "absent"
# gate says "absent" for the right reason of the command and the wrong one of the gate. `aws-lc-rs` is spelt as Cargo.lock spells it
# (gate 2 fails when the graph has none, so a misspelling there is caught); `native-tls` and `openssl-sys` are the names as the
# author knows them and were NOT read from crates.io on 2026-11-15: *unverified*. A reviewer who moves or adds a name checks it
# against crates.io (or `cargo search`, `cargo info`) by hand.
set -eu

flags=${CARGO_FLAGS:---locked}
fail=0
say() { echo "$1"; }
bad() { echo "FAIL $1"; fail=1; }

# The one place `flags` is expanded: a list of words, on purpose. No colour: the text of cargo's error is compared, and
# CI sets CARGO_TERM_COLOR=always (*seen 2026-11-15*: the escape codes around `error` made "absent" read as a failure).
ct() {
  # shellcheck disable=SC2086
  CARGO_TERM_COLOR=never cargo tree $flags "$@"
}

err=$(mktemp)
trap 'rm -f "$err"' EXIT

# present <cargo tree args...>: prints the tree on stdout and returns 0 when the command succeeds, 3 when it fails. The failure
# text is in $err. (No pipe: the exit code of cargo itself is read.)
run() {
  if out=$(ct "$@" 2> "$err"); then
    return 0
  fi
  return 3
}

# absent <name> <cargo tree args...>: 0 when `cargo tree <args> -i <name>` says exactly that the package is not in the graph,
# 1 when the package is in it, 2 when the command failed any other way (the text is in $err).
absent() {
  name=$1
  shift
  if run "$@" -i "$name"; then
    return 1
  fi
  if [ "$(grep -c '^error' "$err")" -eq 1 ] \
    && grep -Fxq "error: package ID specification \`$name\` did not match any packages" "$err"; then
    return 0
  fi
  return 2
}

# The function `absent` is shown, in this run, to see a package that is there (`aws-lc-rs`: rustls's provider, in every build of this
# workspace) and one that is not.
control_absent() {
  rc=0
  absent aws-lc-rs || rc=$?
  if [ "$rc" -eq 1 ]; then say "ok   control: absent() says aws-lc-rs is present"; else bad "control: absent() answered $rc for aws-lc-rs, which is in the graph"; fi
  rc=0
  absent aap-surely-not-a-package-zz || rc=$?
  if [ "$rc" -eq 0 ]; then say "ok   control: absent() says a name that is not there is absent"; else bad "control: absent() answered $rc for a made-up name ($(head -c 300 "$err"))"; fi
}

# The names this script asks about must be real: a package of the graph is found by the same command.
control() {
  if run -i "$1" && [ -n "$out" ]; then say "ok   control: $1 is found in the graph"; else bad "control: $1 is not found ($(head -c 300 "$err"))"; fi
}

# 1. Only rustls's own `rustls feature "x"` lines count: `hyper-rustls feature` and `tokio-rustls feature` are other crates'.
if run -e features,normal -i rustls; then
  tree=$out
  features=$(printf '%s\n' "$tree" | grep -Eo '(^|[^-a-z_])rustls feature "[^"]*"' | sed 's/.*feature "\(.*\)"/\1/' | sort -u | tr '\n' ' ')
  want='aws-lc-rs aws_lc_rs log logging std tls12 '
  if [ "$features" = "$want" ]; then say "ok   rustls has exactly the features: $features"; else bad "rustls features are '$features', expected '$want'"; fi
  if printf '%s\n' "$tree" | grep -Eq '(^|[^-a-z_])ring( |$)'; then bad "rustls reaches ring"; else say "ok   rustls does not reach ring"; fi
else
  bad "cargo tree for rustls failed: $(head -c 300 "$err")"
fi

# 2
control aws-lc-rs
# `ring` stays in Cargo.lock as an optional dependency of rustls-webpki that no feature turns on, so the name is "in the lock file"
# and `cargo tree` answers "nothing to print" (exit 0, empty output) instead of "did not match any packages". Both are "absent".
# Every feature and every target are in the graph asked about.
if run --workspace --all-features --target all -e all -i ring; then
  if [ -z "$out" ]; then say "ok   no ring (in no feature and no target)"; else bad "ring is in the dependency graph: $out"; fi
elif absent ring --workspace --all-features --target all -e all; then
  say "ok   no ring"
else
  bad "the check for ring failed: $(head -c 300 "$err")"
fi
if run -e normal -i aws-lc-rs; then
  if printf '%s\n' "$out" | grep -Eq 'rustls v'; then say "ok   aws-lc-rs is rustls's provider"; else bad "aws-lc-rs is not reached through rustls: $out"; fi
else
  bad "cargo tree for aws-lc-rs failed: $(head -c 300 "$err")"
fi

# 3
control reqwest
control_absent
for p in native-tls openssl-sys; do
  if absent "$p"; then
    say "ok   no $p"
  else
    case $? in
      1) bad "$p is in the dependency graph" ;;
      *) bad "the check for $p failed: $(head -c 300 "$err")" ;;
    esac
  fi
done

# 4
if run -i reqwest; then
  versions=$(printf '%s\n' "$out" | grep -Eo '^reqwest v[0-9.]+' | sort -u)
  if [ "$(printf '%s\n' "$versions" | wc -l)" -eq 1 ] && printf '%s\n' "$versions" | grep -Eq '^reqwest v0\.13\.[0-9]+$'; then
    say "ok   one reqwest: $versions"
  else
    bad "reqwest is '$versions': one 0.13"
  fi
else
  bad "cargo tree for reqwest failed: $(head -c 300 "$err")"
fi

# 5 (opt-in)
if [ -n "${BASE_REF:-}" ]; then
  if ! git rev-parse --verify --quiet "$BASE_REF^{commit}" > /dev/null; then
    bad "BASE_REF '$BASE_REF' is not a commit of this repository"
  elif ! base=$(git merge-base "$BASE_REF" HEAD); then
    bad "no merge base of '$BASE_REF' and HEAD"
  else
    added=$(git diff "$base" -- Cargo.lock | grep '^+name = ' | sed 's/^+name = "\(.*\)"/\1/' | sort -u | tr '\n' ' ')
    extra=""
    for n in $added; do
      case " ${ALLOW_NEW_PACKAGES:-} " in *" $n "*) ;; *) extra="$extra $n" ;; esac
    done
    if [ -z "$extra" ]; then say "ok   the lock file gains only: ${added:-nothing}"; else bad "the lock file gains packages that were not decided on:$extra"; fi
  fi
fi

if [ "$fail" -eq 0 ]; then echo "dependency gates passed"; else echo "dependency gates FAILED"; exit 1; fi
