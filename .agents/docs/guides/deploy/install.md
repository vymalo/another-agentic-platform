# Install the operator — agent notes

The page for people is [`docs/guides/deploy/install.md`](../../../../docs/guides/deploy/install.md).

## What the chart refuses — the printed location

The checks live in `_validate.tpl`, which `templates/servicemonitor.yaml` includes, and Helm reports the caller's line, so each of the four refusals prints `templates/servicemonitor.yaml:1:4` as its location. Ignore it. The sentence that left the page for people: "`_validate.tpl` stops a render that would deploy something other than what the values say. Four refusals on the values above, each run with `helm template`. Each prints `templates/servicemonitor.yaml:1:4` as its location. Ignore it: the checks live in `_validate.tpl`, which that template includes."

*Verified 2026-11-27* with `gh run view`: on `main` at commit `1d17e42` (tag `sha-1d17e42`), checked on 2026-11-27, run 45922615534 of `operator.yml` (including `operator-e2e` and `store-cnpg`) and run 45922615533 of `operator-image.yml` (including `operator-coder-e2e`, `namespaces-e2e`, `leader-e2e` and `push`) ended in success.

## `HOST` and `PORT` (ANR-1564)

The rule is `env_address` + `Config::parse_with` in `bin/operator/src/config.rs`: the pair fills `listen.registry` on the YAML **document** before the types see it, and only when that key is absent or null, so `deny_unknown_fields` and `bin/operator/config.schema.json` (generated from the types) do not move. `load` is the only caller that reads the environment; `parse` never does, so the config tests are hermetic. `--check` prints `the registry listens on <addr>` as a **second** line, because `render-check.sh` and the workflow grep the first (`: ok`). Tests: `host_and_port_fill_the_registry_listener_only_when_the_file_leaves_it_out`.
