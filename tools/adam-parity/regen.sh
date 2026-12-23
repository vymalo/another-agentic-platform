#!/usr/bin/env sh
# Regenerate the parity goldens of `aap-domain` (crates/domain/tests/golden/*.json) from what the
# adam-rs chart `deploy/coder` renders, or check that the checked-in ones are what it renders.
#
# Run by hand: it needs `helm` 4 (AD-067: Helm 4 only; the goldens' `source.helm` says which), `python3` with PyYAML, and a clone of
# https://github.com/vymalo/another-adam-rs that contains the revision below. It needs no cluster,
# and no network when the clone is there. CI does not run it (the chart is in another repository).
#
#   ADAM_RS_DIR=~/src/another-adam-rs sh tools/adam-parity/regen.sh          # rewrite the goldens
#   ADAM_RS_DIR=~/src/another-adam-rs sh tools/adam-parity/regen.sh --check  # diff, write nothing
#
# To move the pin: change ADAM_RS_REV here and in crates/domain/tests/golden/README.md, run it, read
# the diff of the goldens (that diff is the change of the env contract), and fix `aap-domain`. The operator's chart goldens carry the pin too
# (`defaultAgentImage`): `UPDATE_GOLDEN=1 sh deploy/operator/tests/render-check.sh` rewrites them, and `sh deploy/operator/tests/render-check.sh` fails when one is stale.
set -eu

# adam-rs aa03090 (v0.41.0, 2026-12-22; the run pod's workspace image 1.100.0-ad9df5b → e0ada7d). Before it, b6ff2ba (2026-12-16; the CPU guard of run pods, #990: `runPods.cpuGuard`, off by default, so no golden gains a variable; the run pod's workspace image 1.100.0-ff349ed → ad9df5b). Before it, abdbd67 (v0.37.0, 2026-12-14; PLAT-3, the pin slice): the `coder` profile of `adam-agent`, settings in `adam.yaml` (ADR 0099, which
# extract.py turns back into variables), run pods labelled `managed-by: adam-agent`, no cache mount. Before it the goldens were at b5d1c7e (2026-11-27: ADR 0038's run pod — `OPENCODE_MODEL` gone everywhere, `MODEL_API_KEY` out of
# the run pod, the admission rule refuses a `secretKeyRef`, an `imagePullSecrets` rule, the workspace pin e6a528f → 8c297d3,
# no `opencode` copied, `RUN_POD_WAIT_SECS` 600 → 1020, #474's activity listener; the newest image that has #474 but not
# adam's PostgreSQL 18 floor). Before it, the goldens were at 4bc6742 (2026-11-14, the last commit of adam-rs's history to
# touch `deploy/coder`: a bump of the image tag, after `3eca052`), and before that K1 read (4bc6742, 2026-11-14: the chart gained the package cache, the access tier cap and the model's three variables; D15d read 581aeed: the coder's local git runs in a sidecar with no secret, #136 and #137, ADR 0041
# open decision 6; `deploy/coder` did not change after it; 7598255 was D15c's: run pods reach the internet only through the egress
# proxy, #134 and #135, ADR 0042; 3f714d0 was D15a's, the coder refuses a GitHub App key file beside local commands, #131; §59a cites
# 0391809, the revision of the goldens before). Full hash read from git.
ADAM_RS_REV="aa03090746b593a212cf79ceed5b325458417d7e"
NAMESPACE="another-agentic-system"

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
golden="$root/crates/domain/tests/golden"
mode=write
[ "${1:-}" = "--check" ] && mode=check

: "${ADAM_RS_DIR:?set ADAM_RS_DIR to a clone of vymalo/another-adam-rs}"
command -v helm >/dev/null 2>&1 || { echo "helm is not on PATH" >&2; exit 2; }

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git -C "$ADAM_RS_DIR" archive "$ADAM_RS_REV" deploy/coder docs/reference/adam-coder.config.schema.json | tar -x -C "$work"
export ADAM_CONFIG_SCHEMA="$work/docs/reference/adam-coder.config.schema.json"
helm_version=$(helm version --short)

status=0
for values in "$here"/cases/*.yaml; do
  case=$(basename "$values" .yaml)
  helm template coder "$work/deploy/coder" --namespace "$NAMESPACE" -f "$values" \
    | python3 "$here/extract.py" > "$work/$case.projection.json"
  # The provenance goes in the file: which chart, which revision, which values, which helm.
  python3 - "$work/$case.projection.json" "$ADAM_RS_REV" "$case" "$helm_version" "$NAMESPACE" > "$work/$case.json" <<'PY'
import json, sys
path, rev, case, helm, ns = sys.argv[1:]
doc = json.load(open(path))
doc["source"] = {
    "repository": "https://github.com/vymalo/another-adam-rs",
    "revision": rev,
    "chart": "deploy/coder",
    "values": f"tools/adam-parity/cases/{case}.yaml",
    "release": "coder",
    "namespace": ns,
    "helm": helm,
    "generatedBy": "tools/adam-parity/regen.sh",
}
json.dump(doc, sys.stdout, indent=2, sort_keys=True)
sys.stdout.write("\n")
PY
  if [ "$mode" = check ]; then
    if ! diff -u "$golden/$case.json" "$work/$case.json"; then
      echo "stale: crates/domain/tests/golden/$case.json" >&2
      status=1
    fi
  else
    cp "$work/$case.json" "$golden/$case.json"
    echo "wrote crates/domain/tests/golden/$case.json"
  fi
done
exit "$status"
