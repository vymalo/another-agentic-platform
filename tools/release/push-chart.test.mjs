// The chart push of release.yml, without a registry: push-chart.sh with a stub `helm` (and a stub `sleep`) first in PATH.
// Run with `node --test tools/release/push-chart.test.mjs` (the `scripts` job of operator-image.yml).
import { strict as assert } from "node:assert";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("./push-chart.sh", import.meta.url));
const digest = `sha256:${"a".repeat(64)}`;
const published = { status: 0, out: `Pulled: ghcr.io/o/charts/c:1.2.3\nDigest: ${digest}\nname: c\n` };
const absent = { status: 1, out: "Error: ghcr.io/o/charts/c:1.2.3: not found\n" };
const pushed = { status: 0, out: `Pushed: ghcr.io/o/charts/c:1.2.3\nDigest: ${digest}\n` };
// The line of run 51015013538, with another digest.
const lag = { status: 1, out: `Error: failed to perform "Tag" on destination: sha256:${"b".repeat(64)}: not found\n` };

// Answers each `helm show` and `helm push` with the next entry of its list; the last entry repeats.
const stub = `#!/usr/bin/env node
const fs = require("node:fs");
const [command] = process.argv.slice(2);
const state = JSON.parse(fs.readFileSync(process.env.STUB_STATE, "utf8"));
state.calls.push(command);
if (command === "pull") {
  const to = process.argv[process.argv.indexOf("--destination") + 1];
  fs.copyFileSync(state.publishedPackage, to + "/c-1.2.3.tgz");
  fs.writeFileSync(process.env.STUB_STATE, JSON.stringify(state));
} else {
  const answer = state[command].length > 1 ? state[command].shift() : state[command][0];
  fs.writeFileSync(process.env.STUB_STATE, JSON.stringify(state));
  process.stderr.write(answer.out);
  process.exitCode = answer.status;
}
`;

function run({ show = [absent], push = [pushed], publishedValues = "tag: 1.2.3\n" }) {
  const root = mkdtempSync(join(tmpdir(), "push-chart-"));
  try {
    const pack = (directory, values) => {
      mkdirSync(join(root, directory, "c"), { recursive: true });
      writeFileSync(join(root, directory, "c", "values.yaml"), values);
      const tgz = join(root, `${directory}.tgz`);
      execFileSync("tar", ["-czf", tgz, "-C", join(root, directory), "c"]);
      return tgz;
    };
    const tgz = pack("ours", "tag: 1.2.3\n");
    const state = join(root, "state.json");
    writeFileSync(state, JSON.stringify({ show, push, calls: [], publishedPackage: pack("theirs", publishedValues) }));
    const bin = join(root, "bin");
    mkdirSync(bin);
    writeFileSync(join(bin, "helm"), stub, { mode: 0o755 });
    writeFileSync(join(bin, "sleep"), '#!/bin/sh\necho "$1" >> "$STUB_SLEEPS"\n', { mode: 0o755 });
    const sleeps = join(root, "sleeps");
    writeFileSync(sleeps, "");
    const result = spawnSync("bash", [script, tgz, "ghcr.io/o/charts", "c", "1.2.3"], {
      encoding: "utf8",
      env: { ...process.env, PATH: `${bin}${delimiter}${process.env.PATH}`, STUB_STATE: state, STUB_SLEEPS: sleeps },
    });
    const { calls } = JSON.parse(readFileSync(state, "utf8"));
    return {
      ...result,
      pushes: calls.filter((call) => call === "push").length,
      waits: readFileSync(sleeps, "utf8").split("\n").filter(Boolean).map(Number),
    };
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

test("a chart that is not published is pushed once, and only its digest is printed", () => {
  const result = run({});
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout, `${digest}\n`);
  assert.equal(result.pushes, 1);
  assert.deepEqual(result.waits, []);
});

test("a registry that does not yet see what it stored is waited for", () => {
  const result = run({ push: [lag, pushed] });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout, `${digest}\n`);
  assert.equal(result.pushes, 2);
  assert.deepEqual(result.waits, [4]);
});

test("the wait is bounded: five tries, a minute in all, then it fails and prints no digest", () => {
  const result = run({ push: [lag] });
  assert.equal(result.status, 1);
  assert.equal(result.stdout, "");
  assert.equal(result.pushes, 5);
  assert.deepEqual(result.waits, [4, 8, 16, 32]);
  assert.match(result.stderr, /::error::.*still not tagged after 5 tries/);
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
    assert.equal(result.status, 1, out);
    assert.equal(result.stdout, "", out);
    assert.equal(result.pushes, 1, out);
    assert.deepEqual(result.waits, [], out);
    assert.ok(result.stderr.includes(out), out);
  }
});

test("published meanwhile with the same values: its digest, and no second push", () => {
  const result = run({ show: [absent, published], push: [lag] });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout, `${digest}\n`);
  assert.equal(result.pushes, 1);
});

test("published meanwhile with other values: stops, and nothing is pushed over it", () => {
  const result = run({ show: [absent, published], push: [lag], publishedValues: "tag: 9.9.9\n" });
  assert.equal(result.status, 1);
  assert.equal(result.stdout, "");
  assert.equal(result.pushes, 1);
  assert.match(result.stderr, /a published chart is never replaced/);
});

test("published already: its digest and no push, or a stop when its values differ", () => {
  const same = run({ show: [published] });
  assert.equal(same.status, 0, same.stderr);
  assert.equal(same.stdout, `${digest}\n`);
  assert.equal(same.pushes, 0);
  const other = run({ show: [published], publishedValues: "tag: 9.9.9\n" });
  assert.equal(other.status, 1);
  assert.equal(other.stdout, "");
  assert.equal(other.pushes, 0);
});

test("a registry that cannot be asked stops the run, before a push and between two", () => {
  const broken = { status: 1, out: "Error: 401 Unauthorized\n" };
  const first = run({ show: [broken] });
  assert.equal(first.status, 1);
  assert.equal(first.pushes, 0);
  const later = run({ show: [absent, broken], push: [lag] });
  assert.equal(later.status, 1);
  assert.equal(later.stdout, "");
  assert.equal(later.pushes, 1);
});
