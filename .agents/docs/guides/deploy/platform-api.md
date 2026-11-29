# Deploy the Platform API — agent notes

The page for people is [`docs/guides/deploy/platform-api.md`](../../../../docs/guides/deploy/platform-api.md).

## What the chart and the binary refuse — the printed location

The checks live in `_validate.tpl`, which `templates/servicemonitor.yaml` includes, and Helm reports the caller's line, so every chart refusal prints `templates/servicemonitor.yaml:1:4` as its location. Ignore it: the message after it is the one that matters. The sentence that left the page for people: "Each row was run, with the values above and one change. Every chart refusal prints `templates/servicemonitor.yaml:1:4` as its location. Ignore it: the checks live in `_validate.tpl`, which that template includes, and the message after it is the one that matters."

*Verified 2026-11-27* with `gh run view`: on `main` at commit `1d17e42` (tag `sha-1d17e42`), checked on 2026-11-27, run 45922615533 of `operator-image.yml`, with `api-e2e`, `api-image` and `chain-e2e` among its jobs, ended in success.

## `HOST` and `PORT` (ANR-1564)

The rule is `env_address` + `ApiConfig::parse_with` in `bin/api/src/config.rs`: the pair is applied to the YAML **document** before the types see it, and only when `listen` is absent or null, so `deny_unknown_fields`, the field's serde default and `--check`'s `: ok` line are unchanged. `load` is the only caller that reads the environment; `parse` never does, which is why the config tests are hermetic. `--check` prints `listening on <addr>` as a **second** line, because `.github/workflows/operator-image.yml` greps `-Fxq '/cfg/config.example.yaml: ok'` and `': ok$'`. Tests: `host_and_port_fill_the_main_listener_only_when_the_file_leaves_it_out`.
