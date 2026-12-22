import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, posix } from "node:path";
import { fileURLToPath } from "node:url";
import { defineMd3Config } from "@vaam-apps/vitepress-md3/config";
import { useSidebar } from "vitepress-openapi";
import { groupIconMdPlugin, groupIconVitePlugin } from "vitepress-plugin-group-icons";
import { DEFAULT_BASE } from "./openapi/shared";
import { loadSpec } from "./openapi/spec";
import { inDepth } from "./theme/in-depth";
import { OUT as CRD_PAGES, renderAll as crdPages } from "./crds/generate.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");

// Sidebar entries for the listed pages, titled by each page's first heading.
function pages(dir: string, files: string[]) {
  return files.map((f) => {
    const text = readFileSync(join(root, dir, f), "utf8").match(/^# (.+)$/m)?.[1];
    return { text: (text ?? f.replace(/\.md$/, "")).replace(/`/g, ""), link: `/${dir}/${f.replace(/\.md$/, "")}` };
  });
}

// The shared section structure: see STRUCTURE.md. The system's and adam-rs's sites use the same one.
// Files are mapped, not moved: docs/architecture/, docs/extensions/ and docs/api/ stay where tools/docs-check and the
// OpenAPI drift test read them.
const sidebar = [
  {
    text: "Overview",
    items: [
      { text: "another-agentic-platform", link: "/" },
    ],
  },
  {
    text: "Get started",
    items: [
      { text: "Get started", link: "/get-started" },
      ...pages("get-started", ["folder-agent.md", "coder.md", "platform-api.md", "tool-server.md"]),
    ],
  },
  {
    text: "Guides",
    collapsed: true,
    items: [
      { text: "Guides", link: "/guides/" },
      ...pages("guides", ["install-aapctl.md"]),
      // A page split under the 2,400-word limit is followed by its parts (the folder named after it).
      {
        text: "Deploy",
        items: pages("guides/deploy", [
          "install.md",
          "platform-api.md",
          "platform-api-dpop.md",
          "platform-api/the-workload-listener-and-its-certificates.md",
          "run-pods.md",
          "run-pods/putting-it-together.md",
          "run-pods/check-a-cluster.md",
          "metering.md",
          "use-a-cnpg-database.md",
          "share-an-audience.md",
          "build-a-tool-set.md",
          "require-image-digests.md",
          "share-an-environment.md",
          "expose-an-agent-on-a-hostname.md",
          "manage-shared-objects.md",
        ]),
      },
      {
        text: "Operate",
        items: pages("guides/operate", [
          "not-ready.md",
          "not-ready/read-the-events.md",
          "upgrade.md",
          "replicas.md",
          "replicas/what-the-chart-refuses.md",
          "read-a-revision-snapshot.md",
          "roll-back-by-moving-a-channel.md",
          "metrics.md",
          "metrics/the-values.md",
          "dashboards.md",
          "traces.md",
          "traces/is-it-working.md",
          "logs.md",
        ]),
      },
    ],
  },
  {
    text: "Reference",
    collapsed: true,
    items: [
      { text: "Reference", link: "/reference/" },
      {
        text: "API",
        items: [
          { text: "The Platform API's contract", link: "/api/" },
          { text: "OpenAPI reference", link: "/reference/openapi" },
          {
            text: "Operations",
            collapsed: true,
            items: useSidebar({
              spec: loadSpec(),
              linkPrefix: "/reference/openapi/operations/",
              tagLinkPrefix: "/reference/openapi/tags/",
            }).generateSidebarGroups(),
          },
          ...pages("api", ["api-catalog.md", "usage-ingest-v1.md", "wire.md"]),
        ],
      },
      {
        text: "CRDs",
        items: [
          { text: "Custom resources", link: "/reference/crds" },
          // Each kind, then the parts the generator splits a long kind into (docs/reference/crds/<Kind>/).
          ...["AgentService", "AgentConfig", "ModelEndpoint", "ToolProvider", "AgentRoute", "ToolUniverse", "AccessPolicy", "SecurityProfile", "AgentEnvironment", "AgentRevision"].flatMap((kind) =>
            crdPages()
              .map(({ file, content }) => ({ rel: posix.relative(CRD_PAGES, file).replace(/\.md$/, ""), content }))
              .filter(({ rel }) => rel === kind || rel.startsWith(`${kind}/`))
              .map(({ rel, content }) => ({
                text: (content.match(/^# (.+)$/m)?.[1] ?? rel).replace(/`/g, ""),
                link: `/reference/crds/${rel}`,
              })),
          ),
        ],
      },
      {
        text: "CLI",
        items: [
          { text: "aapctl", link: "/reference/cli" },
          // The parts of bin/cli/README.md (bin/cli/docs/), each included by its page under reference/cli/.
          { text: "aapctl over the Platform API", link: "/reference/cli/platform-api" },
          { text: "aapctl login in the browser", link: "/reference/cli/browser-login" },
          { text: "aapctl login, continued", link: "/reference/cli/browser-login-2" },
        ],
      },
      {
        text: "Extensions",
        items: [
          { text: "Extensions", link: "/extensions/" },
          ...pages("extensions", ["release-channels-v1.md", "agent-registry-v1.md", "agent-registry-v1/audience.md", "activity-v1.md"]),
        ],
      },
    ],
  },
  {
    text: "Architecture",
    collapsed: true,
    items: [
      { text: "Concepts", link: "/concepts" },
      { text: "Index", link: "/architecture/" },
      ...pages("architecture", [
        "01-introduction-and-goals.md",
        "03-context-and-scope.md",
        "05-building-block-view.md",
        "05a-types-and-ports.md",
        "05b-kubernetes-adapters.md",
        "05c-platform-api-and-clients.md",
        "05d-controller-and-registry.md",
        "05e-sleep-wake-and-meter.md",
        "05f-usage-and-traces.md",
        "05g-binaries-images-and-deploy.md",
        "05h-crates-to-binaries.md",
        "05i-how-the-blocks-are-checked.md",
        "09-architecture-decisions.md",
        "12-glossary.md",
        "10-control-plane-and-crds.md",
      ]),
    ],
  },
  {
    text: "Contributing",
    items: [
      { text: "How to contribute", link: "/contributing" },
      { text: "Writing docs", link: "/writing-docs" },
      { text: "Repository layout", link: "/reference/layout" },
    ],
  },
];

// Prose writes <agent> or <ThreadShare> meaning a placeholder; Vue would read it as a component and fail the build.
// Only real HTML elements pass through, everything else is shown as the text it is.
// The API pages (reference/openapi.md and the tags/ and operations/ routes) also use `script` and the components of
// vitepress-openapi: those are allowed there and nowhere else.
const API_ONLY = ["script", "oaspec", "oaoperation", "permissionstable"];
const isApiPage = (relativePath = "") => /^reference\/openapi(\.md|\/)/.test(relativePath);
const HTML = new Set(
  "a abbr blockquote br code details dd div dl dt em figcaption figure h1 h2 h3 h4 h5 h6 hr i img kbd li ol p picture pre small source span strong sub summary sup table tbody td tfoot th thead tr u ul video".split(" "),
);
export function escapeUnknownTags(md: any) {
  // `{{` is a Vue expression to the compiler; the docs mean the characters.
  const render = md.render.bind(md);
  md.render = (src: string, env: unknown) => render(src, env).replace(/\{\{/g, "&#123;&#123;");
  for (const rule of ["html_inline", "html_block"]) {
    const original = md.renderer.rules[rule];
    md.renderer.rules[rule] = (tokens: any, i: number, ...rest: any[]) => {
      const env = rest[1] as { relativePath?: string } | undefined;
      const content: string = tokens[i].content;
      const tags = [...content.matchAll(/<\/?([A-Za-z][\w-]*)/g)].map((m) => m[1].toLowerCase());
      const wellFormed = /^\s*(<\/?[A-Za-z][\w-]*(\s+[\w:-]+(="[^"]*")?)*\s*\/?>\s*)+$/.test(content) || tokens[i].type === "html_block";
      if (wellFormed && tags.every((t) => HTML.has(t) || (API_ONLY.includes(t) && isApiPage(env?.relativePath)))) return original(tokens, i, ...rest);
      return md.utils.escapeHtml(content).replace(/\{\{/g, "&#123;&#123;");
    };
  }
}

// GitHub's slug: lowercase, drop everything but letters, digits, marks, space, `-` and `_`, each space becomes `-`.
export function githubSlug(s: string): string {
  return s.trim().toLowerCase().replace(/[^\p{L}\p{M}\p{N}_ -]/gu, "").replace(/ /g, "-");
}

// Pages that are an `<!--@include: -->` of a file outside docs/ (the aapctl reference: bin/cli/README.md and its parts in
// bin/cli/docs/). Their links are written from the included file, so they resolve from its folder, and a link to another
// included file lands on the page that includes it.
const includedBy = new Map<string, string>();
const includeOf = new Map<string, string>();
for (const page of ["reference/cli.md", ...readdirSync(join(root, "reference/cli")).map((f) => `reference/cli/${f}`)]) {
  const target = readFileSync(join(root, page), "utf8").match(/<!--@include: (\S+?)-->/)?.[1];
  if (!target) continue;
  const file = posix.normalize(posix.join(posix.dirname(page), target));
  includeOf.set(page, file);
  includedBy.set(file, page);
}

export default defineMd3Config({
  title: "another-agentic-platform",
  description: "A Kubernetes-native platform for durable, versioned AI agent services on disposable compute.",
  base: process.env.DOCS_BASE ?? DEFAULT_BASE,
  cleanUrls: true,
  // VitePress serves index.md; these READMEs are the folders' own index pages and stay where they are.
  rewrites: { "architecture/README.md": "architecture/index.md", "api/README.md": "api/index.md" },
  // Links that leave docs/ are rewritten to GitHub below, so every dead link left fails the build.
  srcExclude: ["**/node_modules/**"],
  themeConfig: {
    md3: { style: "expressive", seed: "#0f766e" },
    nav: [
      { text: "Overview", link: "/" },
      { text: "Get started", link: "/get-started" },
      { text: "Reference", link: "/reference/" },
      { text: "Architecture", link: "/architecture/" },
      { text: "Decisions", link: "/architecture/09-architecture-decisions" },
    ],
    sidebar,
    outline: { level: [2, 3] },
    search: { provider: "local" },
    editLink: { pattern: "https://github.com/vymalo/another-agentic-platform/edit/main/docs/:path" },
  },
  markdown: {
    // GitHub's heading ids, so a `#59a-...` or `#ad-053--...` link written for GitHub lands here too: VitePress would
    // prefix `_` to an id that starts with a digit and keep the em dash. Repeats become -1, -2 (the anchor plugin does that).
    anchor: { slugify: githubSlug },
    config: (md: any) => {
      // STRUCTURE.md v3: the `::: in-depth` container, and the icons before a titled fence.
      md.use(inDepth);
      md.use(groupIconMdPlugin);
      escapeUnknownTags(md);
      // The rewrites above serve a folder's README.md as its index; a link written to the file (which tools/docs-check
      // resolves) must land on that index, not on a page that does not exist.
      md.core.ruler.push("readme-links", (state: any) => {
        const repo = "https://github.com/vymalo/another-agentic-platform";
        const page = state.env?.relativePath ?? "index.md";
        const from = posix.dirname(includeOf.get(page) ?? page);
        for (const block of state.tokens)
          for (const t of block.children ?? [])
            if (t.type === "link_open") {
              const href = t.attrGet("href");
              if (!href || href.startsWith("#") || href.startsWith("/") || /^[a-z][a-z0-9+.-]*:/i.test(href)) continue;
              const [, path, rest = ""] = href.match(/^([^#?]*)(.*)$/)!;
              const resolved = posix.normalize(posix.join(from, decodeURI(path)));
              const isDir = path.endsWith("/") || posix.extname(resolved) === "";
              const outside = resolved === ".." || resolved.startsWith("../");
              const including = includedBy.get(resolved);
              if (including) {
                t.attrSet("href", posix.relative(posix.dirname(page), including) + rest);
                continue;
              }
              // A link out of docs/, or to a file in docs/ that is not a page (json, yaml, images): the file on GitHub.
              if (outside || (posix.extname(resolved) !== "" && posix.extname(resolved) !== ".md")) {
                const repoPath = outside ? posix.normalize(resolved.replace(/^(\.\.\/)/, "")) : `docs/${resolved}`;
                t.attrSet("href", `${repo}/${isDir ? "tree" : "blob"}/main/${repoPath.replace(/\/$/, "")}${rest}`);
                continue;
              }
              t.attrSet("href", href.replace(/(^|\/)README\.md(?=#|$)/, "$1index.md"));
            }
      });
    },
  },
  // The icons of the titled fences come from the bundled sets; nothing is fetched at build time (STRUCTURE.md v3).
  vite: {
    plugins: [
      groupIconVitePlugin({
        customIcon: {
          terminal: "vscode-icons:file-type-shell",
          sh: "vscode-icons:file-type-shell",
          docker: "logos:docker-icon",
          compose: "logos:docker-icon",
          helm: "vscode-icons:file-type-helm",
          kubectl: "logos:kubernetes",
          kubernetes: "logos:kubernetes",
          cargo: "vscode-icons:file-type-cargo",
          rust: "vscode-icons:file-type-rust",
        },
      }),
    ],
  },
});
