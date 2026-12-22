// The chart push of release.yml, without a registry: the `run:` block of the `publish` job's step `charts`, read from the
// workflow itself, with a stub `helm`, `cosign` and `sleep` first in PATH.
// Run with `node --test tools/release/push-chart.test.mjs` (the `scripts` job of operator-image.yml, and release.yml on a pull request).
import { strict as assert } from "node:assert";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import test from "node:test";

// No YAML parser is installed in the jobs that run this, so the block is cut out by its indentation: jobs at two spaces, steps
// at six, a `run: |` body at ten. Anything not found fails the test.
const workflow = readFileSync(new URL("../../.github/workflows/release.yml", import.meta.url), "utf8");

function publishJob() {
  const [, job] = workflow.match(/^  publish:\n((?:(?:    .*)?\n)+)/m) ?? [];
  assert.ok(job, "release.yml has no `publish` job");
  return job;
}

function chartsStep() {
  const steps = publishJob().split(/^      - /m).filter((step) => /^id: charts$/m.test(step.replace(/^ {8}/gm, "")));
  assert.equal(steps.length, 1, "the `publish` job has no single step with id `charts`");
  const [, block] = steps[0].match(/^        run: \|\n((?:(?: {10}.*)?\n)+)/m) ?? [];
  assert.ok(block, "the step `charts` has no `run: |` block");
  const run = block.replace(/^ {10}/gm, "");
  assert.ok(!run.includes("${{"), "the step's run block holds an expression this test cannot fill in");
  return run;
}

const script = chartsStep();
const names = ["aap-operator", "aap-operator-crds"];
const [first, second] = names;
const version = "1.2.3";
const repository = "ghcr.io/o/charts";
const digest = `sha256:${"a".repeat(64)}`;
const crdsDigest = `sha256:${"c".repeat(64)}`;
const signed = (name, value) => `sign --yes ${repository}/${name}@${value}`;
const published = { status: 0, out: `Pulled: ghcr.io/o/charts/c:1.2.3\nDigest: ${digest}\nname: c\n` };
const absent = { status: 1, out: "Error: ghcr.io/o/charts/c:1.2.3: not found\n" };
const pushed = { status: 0, out: `Pushed: ghcr.io/o/charts/c:1.2.3\nDigest: ${digest}\n` };
// The line of run 51015013538, with another digest.
const lag = { status: 1, out: `Error: failed to perform "Tag" on destination: sha256:${"b".repeat(64)}: not found\n` };

const pushedCrds = { status: 0, out: `Digest: ${crdsDigest}\n` };

// Answers each `helm show` and `helm push` of a chart with the next entry of its list; the last entry repeats.
const stub = `#!/usr/bin/env node
const fs = require("node:fs");
const [command, ...args] = process.argv.slice(2);
if (command === "registry") process.exit(0);
const state = JSON.parse(fs.readFileSync(process.env.STUB_STATE, "utf8"));
const target = command === "push" ? args[0] : command === "show" ? args[1] : args[0];
const name = target.includes("crds") ? "aap-operator-crds" : "aap-operator";
state.calls.push(command + " " + name);
let answer = { status: 0, out: "" };
if (command === "pull") {
  const to = args[args.indexOf("--destination") + 1];
  fs.copyFileSync(state.charts[name].publishedPackage, to + "/" + name + "-1.2.3.tgz");
} else {
  const answers = state.charts[name][command];
  answer = answers.length > 1 ? answers.shift() : answers[0];
}
fs.writeFileSync(process.env.STUB_STATE, JSON.stringify(state));
process.stderr.write(answer.out);
process.exitCode = answer.status;
`;

// The scenario is the first chart's; the second is absent and pushes at once unless a test says otherwise.
function run({ show = [absent], push = [pushed], publishedValues = "tag: 1.2.3\n" } = {}) {
  const root = mkdtempSync(join(tmpdir(), "push-chart-"));
  try {
    const pack = (directory, name, values, file) => {
      mkdirSync(join(root, directory, name), { recursive: true });
      writeFileSync(join(root, directory, name, "values.yaml"), values);
      execFileSync("tar", ["-czf", file, "-C", join(root, directory), name]);
      return file;
    };
    mkdirSync(join(root, "charts"));
    const charts = {};
    for (const name of names) {
      pack(`ours-${name}`, name, "tag: 1.2.3\n", join(root, "charts", `${name}-${version}.tgz`));
      charts[name] = {
        show: name === first ? show : [absent],
        push: name === first ? push : [pushedCrds],
        publishedPackage: pack(`theirs-${name}`, name, publishedValues, join(root, `theirs-${name}.tgz`)),
      };
    }
    const state = join(root, "state.json");
    writeFileSync(state, JSON.stringify({ charts, calls: [] }));
    const bin = join(root, "bin");
    mkdirSync(bin);
    writeFileSync(join(bin, "helm"), stub, { mode: 0o755 });
    writeFileSync(join(bin, "cosign"), '#!/bin/sh\necho "$*" >> "$STUB_SIGNED"\n', { mode: 0o755 });
    writeFileSync(join(bin, "sleep"), '#!/bin/sh\necho "$1" >> "$STUB_SLEEPS"\n', { mode: 0o755 });
    const files = Object.fromEntries(["signed", "sleeps", "output", "summary", "step.sh"].map((f) => [f, join(root, f)]));
    for (const file of Object.values(files)) writeFileSync(file, "");
    writeFileSync(files["step.sh"], script);
    // `bash -e {0}` is how the runner starts a `run:` block on Linux.
    const result = spawnSync("bash", ["-e", files["step.sh"]], {
      encoding: "utf8",
      env: {
        ...process.env,
        PATH: `${bin}${delimiter}${process.env.PATH}`,
        ACTOR: "someone",
        GHCR_TOKEN: "test-only",
        CHARTS: repository,
        VERSION: version,
        RUNNER_TEMP: root,
        GITHUB_OUTPUT: files.output,
        GITHUB_STEP_SUMMARY: files.summary,
        STUB_STATE: state,
        STUB_SIGNED: files.signed,
        STUB_SLEEPS: files.sleeps,
      },
    });
    const lines = (file) => readFileSync(file, "utf8").split("\n").filter(Boolean);
    const { calls } = JSON.parse(readFileSync(state, "utf8"));
    return {
      status: result.status,
      log: result.stdout + result.stderr,
      pushes: calls.filter((call) => call === `push ${first}`).length,
      reachedSecond: calls.some((call) => call.endsWith(` ${second}`)),
      signed: lines(files.signed),
      output: lines(files.output),
      waits: lines(files.sleeps).map(Number),
    };
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

const both = [signed(first, digest), signed(second, crdsDigest)];

// A run that stops at the first chart signs nothing, records nothing and does not go on to the second.
function assertStopped(result, message) {
  assert.notEqual(result.status, 0, message);
  assert.deepEqual(result.signed, [], message);
  assert.deepEqual(result.output, [], message);
  assert.equal(result.reachedSecond, false, message);
}

test("the signing job checks out no code", () => {
  assert.doesNotMatch(publishJob(), /actions\/checkout/);
});

test("charts that are not published are pushed once each, and each pushed digest is signed once", () => {
  const result = run();
  assert.equal(result.status, 0, result.log);
  assert.equal(result.pushes, 1);
  assert.deepEqual(result.signed, both);
  assert.deepEqual(result.output, [`aap_operator=${digest}`, `aap_operator_crds=${crdsDigest}`]);
  assert.deepEqual(result.waits, []);
});

test("a registry that does not yet see what it stored is waited for", () => {
  const result = run({ push: [lag, pushed] });
  assert.equal(result.status, 0, result.log);
  assert.equal(result.pushes, 2);
  assert.deepEqual(result.signed, both);
  assert.deepEqual(result.waits, [4]);
});

test("the wait is bounded: five tries, a minute in all, then it fails and signs nothing", () => {
  const result = run({ push: [lag] });
  assertStopped(result, result.log);
  assert.equal(result.pushes, 5);
  assert.deepEqual(result.waits, [4, 8, 16, 32]);
  assert.match(result.log, /::error::.*still not tagged after 5 tries/);
});

test("any other failure of the push stops at once, with helm's output", () => {
  for (const out of [
    "Error: unexpected status from POST request: 403 Forbidden: denied: permission_denied\n",
    'Error: failed to do request: Head "https://ghcr.io/v2/": dial tcp: i/o timeout\n',
    `Error: failed to perform "Push" on destination: sha256:${"b".repeat(64)}: not found\n`,
    'Error: failed to perform "Tag" on destination: unauthorized\n',
    "Error: repository not found\n",
  ]) {
    const result = run({ push: [{ status: 1, out }, pushed] });
    assertStopped(result, out);
    assert.equal(result.pushes, 1, out);
    assert.deepEqual(result.waits, [], out);
    assert.ok(result.log.includes(out), out);
  }
});

test("published meanwhile with the same values: the tag's digest is signed, with no second push", () => {
  const result = run({ show: [absent, published], push: [lag] });
  assert.equal(result.status, 0, result.log);
  assert.equal(result.pushes, 1);
  assert.deepEqual(result.signed, both);
});

test("published meanwhile with other values: stops, and nothing is pushed over it or signed", () => {
  const result = run({ show: [absent, published], push: [lag], publishedValues: "tag: 9.9.9\n" });
  assertStopped(result, result.log);
  assert.equal(result.pushes, 1);
  assert.match(result.log, /a published chart is never replaced/);
});

test("published already: its digest is signed with no push, or a stop when its values differ", () => {
  const same = run({ show: [published] });
  assert.equal(same.status, 0, same.log);
  assert.equal(same.pushes, 0);
  assert.deepEqual(same.signed, both);
  const other = run({ show: [published], publishedValues: "tag: 9.9.9\n" });
  assertStopped(other, other.log);
  assert.equal(other.pushes, 0);
});

test("a registry that cannot be asked stops the run, before a push and between two", () => {
  const broken = { status: 1, out: "Error: 401 Unauthorized\n" };
  const before = run({ show: [broken] });
  assertStopped(before, before.log);
  assert.equal(before.pushes, 0);
  const between = run({ show: [absent, broken], push: [lag] });
  assertStopped(between, between.log);
  assert.equal(between.pushes, 1);
});
