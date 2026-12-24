// Generates one Reference page per CRD kind from the checked-in CRDs, and the drift check that holds them to it.
//
// `deploy/crds/agents.vymalo.com.yaml` is the source of truth (`cargo run -p aap-operator -- crdgen`, and a CI test
// fails when the file drifts from the command). The pages are committed so the site's build reads only the site;
// `npm run check-crds` fails when the CRDs change and the pages do not, and `npm run crds` rewrites them.
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { parseAllDocuments } from "yaml";

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "../../..");

/** The checked-in CRDs, the one file that is the schema. */
export const CRDS = join(root, "deploy/crds/agents.vymalo.com.yaml");
/** Where the generated pages live. */
export const OUT = join(root, "docs/reference/crds");

const BOUNDS = [
  "format",
  "minLength",
  "maxLength",
  "minItems",
  "maxItems",
  "minProperties",
  "maxProperties",
  "pattern",
  "enum",
  "minimum",
  "maximum",
];
// A table cell is read, not stored: the whole description is in the CRD the page links.
const DESCRIPTION_MAX = 260;
const MAX_DEPTH = 12;

// A code span (a run of backticks up to the next run of the same length) or one backslash.
const SPAN_OR_BACKSLASH = /(?<!`)(`+)(?!`)[\s\S]*?(?<!`)\1(?!`)|\\/g;
// Backslashes first, then pipes, so Markdown shows the source: outside a code span it reads `\\` as one backslash, and
// would drop the one in `\.` or `\|`; inside a span a backslash is literal and stays single.
const escapeText = (text) =>
  String(text ?? "").replace(SPAN_OR_BACKSLASH, (found) => (found === "\\" ? "\\\\" : found)).replace(/\|/g, "\\|");
// For prose: whitespace runs are one space.
const cell = (text) => escapeText(text).replace(/\s+/g, " ").trim();
// For a cell that holds code: its spaces are part of the value. Only a line break goes, because it would end the row.
const escapeCell = (text) => escapeText(text).replace(/[\r\n]+/g, " ");
const code = (text) =>
  `<code>${String(text).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;")}</code>`;

function typeOf(schema) {
  if (!schema || typeof schema !== "object") return "—";
  if (Array.isArray(schema.oneOf) || Array.isArray(schema.anyOf)) {
    const alternatives = (schema.oneOf ?? schema.anyOf).map(typeOf).filter((t) => t !== "—");
    return [...new Set(alternatives)].join(" or ") || "—";
  }
  const type = schema.type ?? (schema.properties ? "object" : schema.items ? "array" : undefined);
  if (type === "array") return `array of ${typeOf(schema.items)}`;
  if (
    type === "object" &&
    schema.additionalProperties &&
    typeof schema.additionalProperties === "object" &&
    !schema.properties
  ) {
    return `map of ${typeOf(schema.additionalProperties)}`;
  }
  return type ?? "—";
}

function boundsOf(schema) {
  const parts = [];
  for (const keyword of BOUNDS) {
    if (schema[keyword] === undefined) continue;
    if (keyword === "enum") {
      parts.push(`one of ${schema[keyword].map((v) => code(JSON.stringify(v))).join(", ")}`);
    } else if (keyword === "pattern") {
      parts.push(`matches ${code(schema[keyword])}`);
    } else {
      parts.push(`${keyword} ${code(schema[keyword])}`);
    }
  }
  for (const rule of schema["x-kubernetes-validations"] ?? []) {
    if (rule.message) parts.push(`rule: ${String(rule.message).replace(/\s+/g, " ").trim()}`);
  }
  return parts.join("; ");
}

function row(path, schema, required) {
  const description = String(schema.description ?? "").replace(/\s+/g, " ").trim();
  const shown = description.length > DESCRIPTION_MAX ? `${description.slice(0, DESCRIPTION_MAX - 1)}…` : description;
  const cells = [
    code(path),
    typeOf(schema),
    required ? "yes" : "no",
    schema.default === undefined ? "—" : code(JSON.stringify(schema.default)),
    boundsOf(schema) || "—",
    shown,
  ];
  // Each cell is built raw and escaped here, once: a pipe from the schema never ends a cell.
  return `| ${cells.map(escapeCell).join(" | ")} |`;
}

/** Every field under `schema`, as one flat table: the path, its type, whether its parent requires it, its default, its
 * bounds and its description. `[]` is an array's element, `{}` a map's value. */
function walk(schema, path, rows, depth) {
  if (!schema || typeof schema !== "object" || depth > MAX_DEPTH) return;
  const required = Array.isArray(schema.required) ? schema.required : [];
  for (const [name, child] of Object.entries(schema.properties ?? {})) {
    const childPath = `${path}.${name}`;
    rows.push(row(childPath, child, required.includes(name)));
    walk(child, childPath, rows, depth + 1);
  }
  if (schema.items && typeof schema.items === "object") {
    walk(schema.items, `${path}[]`, rows, depth + 1);
  }
  const value = schema.additionalProperties;
  if (value && typeof value === "object" && value.properties) {
    const valuePath = `${path}{}`;
    rows.push(row(valuePath, value, false));
    walk(value, valuePath, rows, depth + 1);
  }
}

function table(rows) {
  return ["| Field | Type | Required | Default | Bounds | Description |", "|---|---|---|---|---|---|", ...rows].join(
    "\n",
  );
}

export function page(kind, crd) {
  const version = crd.spec.versions[0];
  const schema = version.schema.openAPIV3Schema;
  const specRows = [];
  walk(schema.properties?.spec ?? {}, "spec", specRows, 0);
  const statusRows = [];
  if (schema.properties?.status) walk(schema.properties.status, "status", statusRows, 0);
  const specRequired = Array.isArray(schema.required) && schema.required.includes("spec");
  const scope = crd.spec.scope === "Namespaced" ? "namespaced" : "cluster-scoped";
  return [
    "---",
    `sidebarTitle: "${kind}"`,
    "---",
    "",
    `# ${kind}`,
    "",
    cell(schema.description),
    "",
    `The object is \`${crd.spec.group}/${version.name}\`, ${scope}, kind \`${crd.spec.names.kind}\`, plural \`${crd.spec.names.plural}\`. ${
      specRequired ? "`spec` is required." : "`spec` is optional."
    } The table is the whole schema, one row per field path: \`[]\` is an array's element, \`{}\` a map's value. A Kubernetes type's own fields are included, because the CRD admits them.`,
    "",
    "## `spec`",
    "",
    table(specRows),
    "",
    ...(statusRows.length
      ? [
          "::: in-depth The status the operator writes",
          "",
          "Only the operator writes `status`; an object a person applies carries none. It is here because `kubectl get -o yaml` shows it.",
          "",
          table(statusRows),
          "",
          ":::",
          "",
        ]
      : []),
    "The CRD itself, with every description whole, is [`deploy/crds/agents.vymalo.com.yaml`](https://github.com/vymalo/another-agentic-platform/blob/main/deploy/crds/agents.vymalo.com.yaml).",
    "",
  ].join("\n");
}

/** The longest page a reader gets (the docs' 10-minute rule, `cargo xtask check docs-guardrails`), counted as `wc -w` counts. */
export const PAGE_WORDS = 2400;
/** What a part's table may hold: the limit less its heading, its line back and room to spare. */
const PART_WORDS = PAGE_WORDS - 200;
const words = (text) => text.split(/\s+/).filter(Boolean).length;

/** The rows of one field: its own, then every row under it, in the order of the whole table. */
function fieldRows(schema, path, required, depth) {
  const rows = [row(path, schema, required)];
  walk(schema, path, rows, depth + 1);
  return rows;
}

/** Consecutive slices of `rows`, each with at most `budget` words. */
function slices(rows, budget) {
  const out = [];
  let current = [];
  for (const line of rows) {
    if (current.length && words([...current, line].join("\n")) > budget) {
      out.push(current);
      current = [];
    }
    current.push(line);
  }
  if (current.length) out.push(current);
  return out;
}

/** The pages of a kind: its page as `page()` writes it when that is within PAGE_WORDS; otherwise a main page with the
 * rows of the fields of `spec`, and a page under `<kind>/` for each run of fields whose rows fit one page (a field too
 * long for one page is cut between rows) and one for `status`. Every row of the single page is on exactly one page. */
export function pagesOf(kind, crd) {
  const whole = page(kind, crd);
  if (words(whole) <= PAGE_WORDS) return [{ path: `${kind}.md`, content: whole }];
  const version = crd.spec.versions[0];
  const schema = version.schema.openAPIV3Schema;
  const spec = schema.properties?.spec ?? {};
  const required = Array.isArray(spec.required) ? spec.required : [];
  const fields = Object.entries(spec.properties ?? {}).map(([name, child]) => {
    const rows = fieldRows(child, `spec.${name}`, required.includes(name), 0);
    return { name, top: rows[0], under: rows.slice(1) };
  });
  const back = (title) => [`# ${kind}: ${title}`, "", `Part of the schema of [${kind}](../${kind}.md).`, ""];
  const parts = [];
  // Fields with rows under them, packed in order; a run of fields shares a page while their rows fit.
  let run = [];
  const flush = () => {
    if (!run.length) return;
    const file = `${kind}/spec-${run[0].name}.md`;
    const title = run.map((f) => `\`spec.${f.name}\``).join(", ");
    const body = run.flatMap((f) => [`## \`spec.${f.name}\``, "", table(f.under), ""]);
    parts.push({ path: file, fields: run.map((f) => f.name), content: [...back(title), ...body].join("\n") });
    run = [];
  };
  for (const field of fields.filter((f) => f.under.length)) {
    const size = words(table(field.under));
    if (size > PART_WORDS) {
      flush();
      slices(field.under, PART_WORDS).forEach((rows, i) => {
        const file = `${kind}/spec-${field.name}${i ? `-${i + 1}` : ""}.md`;
        const title = `\`spec.${field.name}\`${i ? ` (${i + 1})` : ""}`;
        const body = [`## \`spec.${field.name}\`${i ? ` (${i + 1})` : ""}`, "", table(rows), ""];
        parts.push({ path: file, fields: i ? [] : [field.name], content: [...back(title), ...body].join("\n") });
      });
      continue;
    }
    if (run.length && words(run.map((f) => table(f.under)).join("\n")) + size > PART_WORDS) flush();
    run.push(field);
  }
  flush();
  const statusRows = [];
  if (schema.properties?.status) walk(schema.properties.status, "status", statusRows, 0);
  const statusParts = slices(statusRows, PART_WORDS).map((rows, i) => ({
    path: `${kind}/status${i ? `-${i + 1}` : ""}.md`,
    content: [
      ...back(`the status the operator writes${i ? ` (${i + 1})` : ""}`),
      "Only the operator writes `status`; an object a person applies carries none. It is here because `kubectl get -o yaml` shows it.",
      "",
      table(rows),
      "",
    ].join("\n"),
  }));
  const specRequired = Array.isArray(schema.required) && schema.required.includes("spec");
  const scope = crd.spec.scope === "Namespaced" ? "namespaced" : "cluster-scoped";
  const pageOf = new Map(parts.flatMap((p) => p.fields.map((f) => [f, p.path])));
  const main = [
    "---",
    `sidebarTitle: "${kind}"`,
    "---",
    "",
    `# ${kind}`,
    "",
    cell(schema.description),
    "",
    `The object is \`${crd.spec.group}/${version.name}\`, ${scope}, kind \`${crd.spec.names.kind}\`, plural \`${crd.spec.names.plural}\`. ${
      specRequired ? "`spec` is required." : "`spec` is optional."
    } The tables of this page and of the pages it lists are the whole schema, one row per field path: \`[]\` is an array's element, \`{}\` a map's value. A Kubernetes type's own fields are included, because the CRD admits them.`,
    "",
    "## `spec`",
    "",
    "The fields of `spec`; the rows under a field are on the page linked after the table.",
    "",
    table(fields.map((f) => f.top)),
    "",
    // GitHub's id of the heading `spec.x` (in backticks): the lower-case path without its dot.
    ...fields
      .filter((f) => pageOf.has(f.name))
      .map((f) => `- [\`spec.${f.name}\`](${pageOf.get(f.name)}#spec${f.name.toLowerCase().replace(/[^a-z0-9_-]/g, "")})`),
    ...statusParts.map((p, i) => `- [\`status\`${i ? ` (${i + 1})` : ""}](${p.path}), which the operator writes`),
    "",
    "The CRD itself, with every description whole, is [`deploy/crds/agents.vymalo.com.yaml`](https://github.com/vymalo/another-agentic-platform/blob/main/deploy/crds/agents.vymalo.com.yaml).",
    "",
  ].join("\n");
  return [{ path: `${kind}.md`, content: main }, ...parts, ...statusParts].map(({ path, content }) => ({ path, content }));
}

/** A made-up CRD whose `spec` is `spec`, so a case can ask for a shape no checked-in CRD has. */
function probe(spec) {
  const schema = { description: "probe", required: ["spec"], properties: { spec } };
  return {
    spec: {
      group: "agents.vymalo.com",
      names: { kind: "Probe", plural: "probes" },
      scope: "Namespaced",
      versions: [{ name: "v1alpha1", schema: { openAPIV3Schema: schema } }],
    },
  };
}

/** The rows of the `spec` table of a probe's page, without the header and its rule. */
function specTable(spec) {
  const section = page("Probe", probe(spec)).split("## `spec`\n\n")[1] ?? "";
  return section.split("\n\n")[0].split("\n").slice(2);
}

/** A row as a Markdown table reads it: only a pipe with no backslash before it ends a cell. */
const splitRow = (row) => row.split(/(?<!\\)\|/).slice(1, -1).map((text) => text.trim());

/** One row, six cells, and cell `index` exactly `expected`: the Markdown, with its escapes. */
function pipeCase(name, field, index, expected) {
  const rows = specTable({ type: "object", properties: { field } });
  const cells = splitRow(rows[0] ?? "");
  const ok = rows.length === 1 && cells.length === 6 && cells[index] === expected;
  return { name, ok, detail: `${cells.length} cells in ${rows[0]}` };
}

/** One row of six cells, and the source's two spaces still two in cell `index`. */
function spacesCase(name, field, index, source) {
  const rows = specTable({ type: "object", properties: { field } });
  const cells = splitRow(rows[0] ?? "");
  const ok = rows.length === 1 && cells.length === 6 && (cells[index] ?? "").includes(source);
  return { name, ok, detail: rows.join(" / ") };
}

/** What the generator does with shapes the checked-in CRDs do not have, as `{ name, ok, detail }`. */
export function unitCases() {
  // `String.raw`: every backslash below is one character, as it is in the page.
  const [pattern, choice, fallback, description, rule] = [
    pipeCase("a pattern with a pipe stays in its cell", { type: "string", pattern: "^(a|b)$" }, 4, String.raw`matches <code>^(a\|b)$</code>`),
    pipeCase("an enum value with a pipe stays in its cell", { type: "string", enum: ["a|b"] }, 4, String.raw`one of <code>"a\|b"</code>`),
    pipeCase("a string default with a pipe stays in its cell", { type: "string", default: "a|b" }, 3, String.raw`<code>"a\|b"</code>`),
    pipeCase(
      "a description with a pipe in a code span stays in its cell",
      { type: "string", description: "the `a|b` value" },
      5,
      "the `a\\|b` value",
    ),
    pipeCase(
      "a rule message with a pipe is escaped once",
      { type: "string", "x-kubernetes-validations": [{ rule: "true", message: "a|b" }] },
      4,
      String.raw`rule: a\|b`,
    ),
  ];
  // Outside a code span Markdown reads `\\` as one backslash, so a backslash of the source is written twice.
  const backslash = pipeCase(
    "a backslash before a pipe is kept",
    { type: "string", pattern: String.raw`a\|b` },
    4,
    String.raw`matches <code>a\\\|b</code>`,
  );
  // Inside a code span it is literal, so it is written once; only the pipe gains its escape.
  const spanBackslash = pipeCase(
    "a backslash in a description's code span is not doubled",
    { type: "string", description: "split on `\\n` or `a\\|b`, not \\. here" },
    5,
    "split on `\\n` or `a\\\\|b`, not \\\\. here",
  );

  const both = {
    type: "object",
    properties: { known: { type: "string" } },
    additionalProperties: { type: "object", properties: { free: { type: "string" } } },
  };
  const mapRows = specTable(both);
  const paths = mapRows.map((row) => splitRow(row)[0]);
  const map = {
    name: "a map beside fixed fields keeps the rows of its value",
    ok: paths.join(",") === ["spec.known", "spec{}", "spec{}.free"].map((path) => `<code>${path}</code>`).join(","),
    detail: `paths: ${paths.join(", ")}`,
  };

  const parent = splitRow(specTable({ type: "object", properties: { field: both } })[0] ?? "");
  const parentType = {
    name: "an object with fixed fields and a map is typed object",
    ok: parent[0] === "<code>spec.field</code>" && parent[1] === "object",
    detail: `cells: ${parent.slice(0, 2).join(", ")}`,
  };

  const namedRows = specTable({ type: "object", properties: { "a|b": { type: "string" } } });
  const named = splitRow(namedRows[0] ?? "");
  const name = {
    name: "a property name with a pipe stays in its cell",
    ok: namedRows.length === 1 && named.length === 6 && named[0] === "<code>spec.a\\|b</code>",
    detail: namedRows.join(" / "),
  };

  const plainRows = specTable({ type: "object", properties: { field: { type: "string" } } });
  const plain = {
    name: "control: a plain string is one row of six cells",
    ok: plainRows.length === 1 && splitRow(plainRows[0]).length === 6,
    detail: plainRows.join(" / "),
  };

  const spaced = [
    spacesCase("a pattern keeps its two spaces", { type: "string", pattern: "^a  b$" }, 4, "^a  b$"),
    spacesCase("a string default keeps its two spaces", { type: "string", default: "a  b" }, 3, '"a  b"'),
  ];

  return [pattern, choice, fallback, description, rule, backslash, spanBackslash, name, map, parentType, plain, ...spaced];
}

/** The pages, in the CRD file's order: `{ file, content }`, one or more per kind (pagesOf). */
export function renderAll() {
  const pages = [];
  for (const document of parseAllDocuments(readFileSync(CRDS, "utf8"))) {
    const crd = document.toJS();
    if (!crd || crd.kind !== "CustomResourceDefinition") continue;
    const kind = crd.spec.names.kind;
    for (const { path, content } of pagesOf(kind, crd)) pages.push({ file: join(OUT, path), content });
  }
  return pages;
}

/** Every page under OUT, its folders included. */
export function existingPages() {
  if (!existsSync(OUT)) return [];
  return readdirSync(OUT, { recursive: true })
    .map((name) => join(OUT, String(name)))
    .filter((file) => file.endsWith(".md"));
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const pages = renderAll();
  const expected = new Set(pages.map((page) => page.file));
  // A page no CRD makes any more (a kind gone, or a part a shorter schema no longer needs) goes.
  for (const file of existingPages()) if (!expected.has(file)) rmSync(file);
  for (const generated of pages) {
    mkdirSync(dirname(generated.file), { recursive: true });
    writeFileSync(generated.file, generated.content);
    console.log(`wrote ${generated.file}`);
  }
}
