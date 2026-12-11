import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import {
  DEFAULT_BASELINE_REL,
  formatBaseline,
  parseBaseline,
  ROUTE_MOCKING_RULES,
  scanRouteMocking,
  scanSourceForRouteMocking,
} from "./lint-e2e-route-mocking.mjs";

const { afterEach, describe, it } = process.env.VITEST
  ? await import("vitest")
  : await import("node:test");

const APP_ROOT = fileURLToPath(new URL("..", import.meta.url));
const SCRIPT_PATH = fileURLToPath(new URL("./lint-e2e-route-mocking.mjs", import.meta.url));
const SPEC_REL = "apps/web/e2e/fixture.spec.ts";
const tempDirs = [];

afterEach(() => {
  for (const dir of tempDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

function createTempTree(files) {
  const root = mkdtempSync(join(tmpdir(), "e2e-route-mocking-test-"));
  tempDirs.push(root);
  writeTree(root, files);
  return root;
}

function writeTree(root, files) {
  for (const [rel, content] of Object.entries(files)) {
    const full = join(root, rel);
    mkdirSync(dirname(full), { recursive: true });
    writeFileSync(full, content, "utf8");
  }
}

function runCli(args) {
  return spawnSync(process.execPath, [SCRIPT_PATH, ...args], {
    cwd: APP_ROOT,
    encoding: "utf8",
  });
}

function gitIn(cwd, args) {
  return execFileSync(
    "git",
    ["-c", "user.email=lint@example.invalid", "-c", "user.name=lint", ...args],
    { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] },
  );
}

const CLEAN_SPEC = [
  'import { test } from "@playwright/test";',
  'test("real server", async ({ page }) => {',
  '  await page.goto("/");',
  "});",
  "",
].join("\n");

const MOCKED_SPEC = [
  'import { test } from "@playwright/test";',
  'test("mocked", async ({ page }) => {',
  '  await page.route("**/api/af/new-thing**", async (route) => {',
  "    await route.fulfill({ status: 200, body: '{}' });",
  "  });",
  "});",
  "",
].join("\n");

function rulesOf(report) {
  return report.violations.map((v) => v.ruleId);
}

describe("lint-e2e-route-mocking analyzer", () => {
  it("flags /api/ interceptions in every supported form and ignores non-api ones", () => {
    const source = [
      'const API = "**/api/projects";',
      'const ASSET = "**/*.png";',
      "export async function setup(page, context, base) {",
      '  await page.route("**/api/af/incidents**", (r) => r.fulfill({ status: 200 }));',
      "  await context.route(API, (r) => r.continue());",
      "  await page.route(/\\/api\\/bots/, (r) => r.abort());",
      `  await page.route(\`${"$"}{base}/api/snapshot\`, (r) => r.continue());`,
      '  await page.route("**/*", (r) => r.continue());',
      "  await page.route((url) => url.pathname.startsWith('/x'), (r) => r.continue());",
      '  await page.routeFromHAR("fixtures/api.har");',
      '  await page.routeWebSocket("**/api/ws", () => {});',
      '  await page.route(ASSET, (r) => r.fulfill({ body: "png" }));',
      '  await page.route("https://cdn.example.invalid/font.woff2", (r) => r.abort());',
      '  await page.unroute("**/api/af/incidents**");',
      "}",
      "async function helper(route) {",
      "  await route.fulfill({ status: 500 });",
      "}",
      "",
    ].join("\n");

    const { occurrences, parseErrors } = scanSourceForRouteMocking(source, SPEC_REL);
    assert.deepEqual(parseErrors, []);
    assert.deepEqual(
      occurrences.map((o) => [o.line, o.ruleId, o.key]),
      [
        [4, ROUTE_MOCKING_RULES.API_ROUTE_INTERCEPT, 'page.route("**/api/af/incidents**")'],
        [
          4,
          ROUTE_MOCKING_RULES.API_ROUTE_FULFILL,
          'r.fulfill @ page.route("**/api/af/incidents**")',
        ],
        [5, ROUTE_MOCKING_RULES.API_ROUTE_INTERCEPT, "context.route(API)"],
        [6, ROUTE_MOCKING_RULES.API_ROUTE_INTERCEPT, "page.route(/\\/api\\/bots/)"],
        [7, ROUTE_MOCKING_RULES.API_ROUTE_INTERCEPT, `page.route(\`${"$"}{base}/api/snapshot\`)`],
        [8, ROUTE_MOCKING_RULES.API_ROUTE_INTERCEPT, 'page.route("**/*")'],
        [
          9,
          ROUTE_MOCKING_RULES.API_ROUTE_INTERCEPT,
          "page.route((url) => url.pathname.startsWith('/x'))",
        ],
        [10, ROUTE_MOCKING_RULES.API_ROUTE_INTERCEPT, 'page.routeFromHAR("fixtures/api.har")'],
        [11, ROUTE_MOCKING_RULES.API_ROUTE_INTERCEPT, 'page.routeWebSocket("**/api/ws")'],
        [17, ROUTE_MOCKING_RULES.API_ROUTE_FULFILL, "route.fulfill @ helper()"],
      ],
    );
  });

  it("closes bypasses: non-/api globs, unknown prefixes, indirect calls, CDP and fetch overrides", () => {
    const source = [
      'import { API } from "./support/urls";',
      "export async function bypass(page, context, client) {",
      '  await page.route("**/snapshot", (r) => r.continue());',
      "  await page.route(/\\/snapshot$/, (r) => r.continue());",
      `  await page.route(\`${"$"}{API}/snapshot\`, (r) => r.continue());`,
      '  await page.route.call(page, "**/api/snapshot", (r) => r.continue());',
      "  const bound = context.route.bind(context);",
      "  await Reflect.apply(page.route, page, []);",
      "  const { route: hook } = page;",
      '  await client.send("Fetch.enable", {});',
      "  await page.addInitScript(() => {",
      "    window.fetch = async () => new Response('{}');",
      "  });",
      '  Object.defineProperty(globalThis, "fetch", { value: null });',
      "  return [bound, hook];",
      "}",
      "",
    ].join("\n");
    const { occurrences } = scanSourceForRouteMocking(source, SPEC_REL);
    assert.deepEqual(
      occurrences.map((o) => [o.line, o.key]),
      [
        [3, 'page.route("**/snapshot")'],
        [4, "page.route(/\\/snapshot$/)"],
        [5, `page.route(\`${"$"}{API}/snapshot\`)`],
        [6, "page.route (indirect)"],
        [7, "context.route (indirect)"],
        [8, "page.route (indirect)"],
        [9, "{ route } (destructured)"],
        [10, "cdp Fetch.enable"],
        [12, "override window.fetch ="],
        [14, "override Object.defineProperty(globalThis)"],
      ],
    );
    assert.ok(occurrences.every((o) => o.ruleId === ROUTE_MOCKING_RULES.API_ROUTE_INTERCEPT));
  });

  it("closes round-2 bypasses: regex alternation, computed CDP names, opaque init scripts, loopback aliases", () => {
    const source = [
      'const k = "route";',
      "export async function bypass2(page, client) {",
      "  await page.route(/snapshot|\\.png$/, (r) => r.continue());",
      "  await client.send(`Fetch.enable`, {});",
      '  await client.send("Fetch." + "fulfillRequest", {});',
      '  await page.addInitScript("window.fetch = () => null");',
      '  await page.addInitScript({ path: "mock-fetch.js" });',
      "  Object.assign(window, { fetch: null });",
      '  await page.route("http://127.0.0.2:4318/**", (r) => r.continue());',
      '  await page[k]("**/api/x", (r) => r.continue());',
      "}",
      "",
    ].join("\n");
    assert.deepEqual(
      scanSourceForRouteMocking(source, SPEC_REL).occurrences.map((o) => [o.line, o.key]),
      [
        [3, "page.route(/snapshot|\\.png$/)"],
        [4, "cdp Fetch.enable"],
        [5, "cdp Fetch.fulfillRequest"],
        [6, 'opaque page.addInitScript("window.fetch = () => null")'],
        [7, 'opaque page.addInitScript({ path: "mock-fetch.js" })'],
        [8, "override Object.assign(window)"],
        [9, 'page.route("http://127.0.0.2:4318/**")'],
        [10, 'page[k]("**/api/x")'],
      ],
    );
  });

  it("fails closed on regexes whose static asset extension is optional or not anchored at the end", () => {
    const source = [
      "export async function optionalExt(page) {",
      "  await page.route(/\\/snapshot(?:\\.png)?$/, (r) => r.fulfill({ body: '{}' }));",
      "  await page.route(/\\/snapshot(\\.png)*$/, (r) => r.fulfill({ body: '{}' }));",
      "  await page.route(/\\/snapshot\\.png/, (r) => r.fulfill({ body: '{}' }));",
      "  await page.route(/\\/snapshot(?:\\.json|\\.png)$/, (r) => r.fulfill({ body: '{}' }));",
      "  await page.route(/\\/snapshot\\.(?:png|json)$/, (r) => r.fulfill({ body: '{}' }));",
      "  await page.route(/snapshot|x\\.png$/, (r) => r.fulfill({ body: '{}' }));",
      "  await page.route(/\\\\.png$/, (r) => r.fulfill({ body: '{}' }));",
      "}",
      "",
    ].join("\n");
    const { occurrences } = scanSourceForRouteMocking(source, SPEC_REL);
    assert.deepEqual(
      occurrences.filter((o) => o.line === 2).map((o) => [o.ruleId, o.key]),
      [
        [ROUTE_MOCKING_RULES.API_ROUTE_INTERCEPT, "page.route(/\\/snapshot(?:\\.png)?$/)"],
        [
          ROUTE_MOCKING_RULES.API_ROUTE_FULFILL,
          "r.fulfill @ page.route(/\\/snapshot(?:\\.png)?$/)",
        ],
      ],
    );
    assert.deepEqual(
      occurrences.map((o) => [o.line, o.ruleId]),
      [2, 3, 4, 5, 6, 7, 8].flatMap((line) => [
        [line, ROUTE_MOCKING_RULES.API_ROUTE_INTERCEPT],
        [line, ROUTE_MOCKING_RULES.API_ROUTE_FULFILL],
      ]),
    );
  });

  it("does not flag unrelated route fields, stats.fetch or latch.fulfill", () => {
    const source = [
      "function spy() {}",
      "export async function fine(page, body, stats, routeLatch) {",
      "  expect(body.route).toBe('/x');",
      "  const { route } = body;",
      "  const pick = ({ route: r }) => r;",
      "  stats.fetch = 1;",
      "  routeLatch.fulfill();",
      "  await page.addInitScript(spy);",
      "  return [route, pick];",
      "}",
      "",
    ].join("\n");
    assert.deepEqual(scanSourceForRouteMocking(source, SPEC_REL).occurrences, []);
  });

  it("does not walk symlinked directories outside the scanned root", () => {
    const outside = createTempTree({
      "deep/x.spec.ts": 'page.route("**/api/outside", (r) => r.continue());\n',
    });
    const root = createTempTree({ [SPEC_REL]: CLEAN_SPEC, [DEFAULT_BASELINE_REL]: "" });
    symlinkSync(outside, join(root, "apps/web/e2e/linked-dir"));
    assert.equal(scanRouteMocking({ rootDir: root }).occurrences.length, 0);
  });

  it("allows external hosts, static assets and non-route fulfill calls", () => {
    const source = [
      "export async function assets(page, deferred) {",
      '  await page.route("https://api.github.com/**", (r) => r.fulfill({ body: "{}" }));',
      "  await page.route(/rapid-cdn\\.png$/, (r) => r.abort());",
      "  await page.route(/\\/fonts\\/[a-z]+\\.(?:woff2|svg)$/, (r) => r.fulfill({ body: '' }));",
      '  await page.route("**/apidocs/logo.png", (r) => r.abort());',
      '  await page.route("**/*.{woff2,svg}", (r) => r.abort());',
      "  deferred.fulfill(1);",
      "}",
      "",
    ].join("\n");
    assert.deepEqual(scanSourceForRouteMocking(source, SPEC_REL).occurrences, []);
  });

  it("scans symlinked specs and dist folders under e2e", () => {
    const root = createTempTree({
      "outside/linked.ts": 'page.route("**/api/linked", (r) => r.continue());\n',
      "apps/web/e2e/dist/built.ts": 'page.route("**/api/built", (r) => r.continue());\n',
      [DEFAULT_BASELINE_REL]: "",
    });
    symlinkSync(join(root, "outside/linked.ts"), join(root, "apps/web/e2e/linked.spec.ts"));
    const report = scanRouteMocking({ rootDir: root });
    assert.deepEqual(
      report.occurrences.map((o) => o.file),
      ["apps/web/e2e/dist/built.ts", "apps/web/e2e/linked.spec.ts"],
    );
  });

  it("reports parse errors instead of silently passing", () => {
    const { occurrences, parseErrors } = scanSourceForRouteMocking(
      'page.route("**/api/x", (r) => {',
      SPEC_REL,
    );
    assert.deepEqual(occurrences, []);
    assert.equal(parseErrors.length, 1);
    assert.equal(parseErrors[0].ruleId, ROUTE_MOCKING_RULES.PARSE_ERROR);
  });

  it("rejects malformed baseline lines", () => {
    const { entries, errors } = parseBaseline(
      [
        `${SPEC_REL}\t${ROUTE_MOCKING_RULES.API_ROUTE_INTERCEPT}\tpage.route("**/api/x")`,
        "",
        `apps/web/src/x.ts\t${ROUTE_MOCKING_RULES.API_ROUTE_INTERCEPT}\tpage.route("**/api/x")`,
        `${SPEC_REL}\tunknown-rule\tpage.route("**/api/x")`,
        "",
      ].join("\n"),
    );
    assert.equal(entries.length, 1);
    assert.deepEqual(
      errors.map((e) => e.line),
      [2, 3, 4],
    );
  });
});

describe("lint-e2e-route-mocking shrink-only baseline", () => {
  it("red: a new page.route('**/api/...') fixture fails; green: removing it passes", () => {
    const root = createTempTree({ [SPEC_REL]: MOCKED_SPEC, [DEFAULT_BASELINE_REL]: "" });

    const red = scanRouteMocking({ rootDir: root });
    assert.equal(red.ok, false);
    assert.deepEqual(rulesOf(red), [
      ROUTE_MOCKING_RULES.API_ROUTE_INTERCEPT,
      ROUTE_MOCKING_RULES.API_ROUTE_FULFILL,
    ]);
    assert.equal(red.growth.mode, "unavailable");

    const cliRed = runCli(["--root", root, "--json"]);
    assert.equal(cliRed.status, 1);
    assert.equal(JSON.parse(cliRed.stdout).summary.total, 2);

    writeTree(root, { [SPEC_REL]: CLEAN_SPEC });
    const green = scanRouteMocking({ rootDir: root });
    assert.equal(green.ok, true);
    assert.equal(green.occurrences.length, 0);
    assert.equal(runCli(["--root", root]).status, 0);
  });

  it("listed legacy occurrences pass, and a fixed one must be removed from the list", () => {
    const root = createTempTree({ [SPEC_REL]: MOCKED_SPEC, [DEFAULT_BASELINE_REL]: "" });
    const listed = formatBaseline(scanRouteMocking({ rootDir: root }).occurrences);
    writeTree(root, { [DEFAULT_BASELINE_REL]: listed });
    assert.equal(scanRouteMocking({ rootDir: root }).ok, true);

    writeTree(root, { [SPEC_REL]: CLEAN_SPEC });
    const stale = scanRouteMocking({ rootDir: root });
    assert.equal(stale.ok, false);
    assert.deepEqual(rulesOf(stale), [
      ROUTE_MOCKING_RULES.STALE_ENTRY,
      ROUTE_MOCKING_RULES.STALE_ENTRY,
    ]);
  });

  it("an unlisted entry added to the baseline fails", () => {
    const root = createTempTree({
      [SPEC_REL]: CLEAN_SPEC,
      [DEFAULT_BASELINE_REL]: `${SPEC_REL}\t${ROUTE_MOCKING_RULES.API_ROUTE_INTERCEPT}\tpage.route("**/api/ghost")\n`,
    });
    const report = scanRouteMocking({ rootDir: root });
    assert.equal(report.ok, false);
    assert.deepEqual(rulesOf(report), [ROUTE_MOCKING_RULES.STALE_ENTRY]);
  });

  it("a second copy of a listed interception fails even though its key is listed once", () => {
    const root = createTempTree({ [SPEC_REL]: MOCKED_SPEC, [DEFAULT_BASELINE_REL]: "" });
    writeTree(root, {
      [DEFAULT_BASELINE_REL]: formatBaseline(scanRouteMocking({ rootDir: root }).occurrences),
    });
    writeTree(root, {
      [SPEC_REL]: MOCKED_SPEC.replace(
        "  });\n});",
        '  });\n  await page.route("**/api/af/new-thing**", (r) => r.continue());\n});',
      ),
    });
    const report = scanRouteMocking({ rootDir: root });
    assert.deepEqual(rulesOf(report), [ROUTE_MOCKING_RULES.API_ROUTE_INTERCEPT]);
  });

  it("a deleted baseline file fails", () => {
    const root = createTempTree({ [SPEC_REL]: CLEAN_SPEC });
    const report = scanRouteMocking({ rootDir: root });
    assert.deepEqual(rulesOf(report), [ROUTE_MOCKING_RULES.BASELINE_MALFORMED]);
  });

  it("growth check: listing a new interception together with the baseline line fails against the git base", () => {
    const repo = createTempTree({});
    const appDir = join(repo, "app");
    writeTree(appDir, {
      [SPEC_REL]: CLEAN_SPEC,
      [DEFAULT_BASELINE_REL]: "",
      "scripts/lint-e2e-route-mocking.mjs": readFileSync(SCRIPT_PATH, "utf8"),
    });
    gitIn(repo, ["init", "-q", "-b", "main"]);
    gitIn(repo, ["add", "."]);
    gitIn(repo, ["commit", "-q", "-m", "base"]);

    writeTree(appDir, { [SPEC_REL]: MOCKED_SPEC });
    writeTree(appDir, {
      [DEFAULT_BASELINE_REL]: formatBaseline(scanRouteMocking({ rootDir: appDir }).occurrences),
    });
    const grew = scanRouteMocking({ rootDir: appDir, growthBase: "main" });
    assert.equal(grew.growth.mode, "git");
    assert.deepEqual(rulesOf(grew), [
      ROUTE_MOCKING_RULES.BASELINE_GREW,
      ROUTE_MOCKING_RULES.BASELINE_GREW,
    ]);

    const unresolved = scanRouteMocking({ rootDir: appDir });
    assert.equal(unresolved.growth.mode, "unresolved");
    assert.ok(unresolved.violations.some((v) => v.key === "growth-base-unresolved"));

    const cli = runCli(["--root", appDir, "--base", "main"]);
    assert.equal(cli.status, 1);
    assert.match(cli.stderr, /e2e-route-mocking-baseline-grew/);

    assert.equal(runCli(["--root", appDir, "--base", "no-such-ref"]).status, 2);
    assert.equal(runCli(["--root", appDir, "--base", "--exec=evil"]).status, 2);
  });

  it("growth check: while the lint is introduced, the list must equal the base commit's own occurrences", () => {
    const repo = createTempTree({});
    const appDir = join(repo, "app");
    writeTree(appDir, { [SPEC_REL]: MOCKED_SPEC });
    gitIn(repo, ["init", "-q", "-b", "main"]);
    gitIn(repo, ["add", "."]);
    gitIn(repo, ["commit", "-q", "-m", "legacy mock before lint"]);
    gitIn(repo, ["checkout", "-q", "-b", "feature"]);
    writeTree(appDir, {
      [DEFAULT_BASELINE_REL]: "",
      "scripts/lint-e2e-route-mocking.mjs": readFileSync(SCRIPT_PATH, "utf8"),
    });
    writeTree(appDir, {
      [DEFAULT_BASELINE_REL]: formatBaseline(scanRouteMocking({ rootDir: appDir }).occurrences),
    });
    const introduced = scanRouteMocking({ rootDir: appDir, growthBase: "main" });
    assert.equal(introduced.growth.mode, "introduced");
    assert.equal(introduced.growth.baseEntries, 2);
    assert.equal(introduced.ok, true);

    writeTree(appDir, {
      "apps/web/e2e/second.spec.ts": 'page.route("**/api/second", (r) => r.continue());\n',
    });
    writeTree(appDir, {
      [DEFAULT_BASELINE_REL]: formatBaseline(scanRouteMocking({ rootDir: appDir }).occurrences),
    });
    assert.deepEqual(rulesOf(scanRouteMocking({ rootDir: appDir, growthBase: "main" })), [
      ROUTE_MOCKING_RULES.BASELINE_GREW,
    ]);
    gitIn(repo, ["add", "."]);
    gitIn(repo, ["commit", "-q", "-m", "grow while introducing"]);
    const committed = scanRouteMocking({ rootDir: appDir, growthBase: "main" });
    assert.equal(committed.growth.mode, "introduced");
    assert.deepEqual(rulesOf(committed), [ROUTE_MOCKING_RULES.BASELINE_GREW]);
  });

  it("growth check: recreating a deleted baseline after the lint exists fails", () => {
    const repo = createTempTree({});
    const appDir = join(repo, "app");
    writeTree(appDir, {
      [SPEC_REL]: CLEAN_SPEC,
      "scripts/lint-e2e-route-mocking.mjs": readFileSync(SCRIPT_PATH, "utf8"),
    });
    gitIn(repo, ["init", "-q", "-b", "main"]);
    gitIn(repo, ["add", "."]);
    gitIn(repo, ["commit", "-q", "-m", "base"]);
    writeTree(appDir, { [DEFAULT_BASELINE_REL]: "" });
    const report = scanRouteMocking({ rootDir: appDir, growthBase: "main" });
    assert.deepEqual(rulesOf(report), [ROUTE_MOCKING_RULES.BASELINE_GREW]);
  });

  it("audits the real repo: every detected legacy interception is baselined and nothing new exists", () => {
    const report = scanRouteMocking({ rootDir: APP_ROOT });
    assert.deepEqual(report.violations, []);
    assert.equal(report.ok, true);
    assert.equal(report.baseline.entries, report.occurrences.length);
    assert.ok(report.scannedFiles > 30);
  });
});
