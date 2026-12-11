import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import {
  DEFAULT_BASELINE_REL,
  formatBaseline,
  globToRegExp,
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

  it("reports parse errors instead of silently passing", () => {
    const { occurrences, parseErrors } = scanSourceForRouteMocking(
      'page.route("**/api/x", (r) => {',
      SPEC_REL,
    );
    assert.deepEqual(occurrences, []);
    assert.equal(parseErrors.length, 1);
    assert.equal(parseErrors[0].ruleId, ROUTE_MOCKING_RULES.PARSE_ERROR);
  });

  it("converts globs the way the probe check expects", () => {
    assert.equal(globToRegExp("**/api/**").test("http://h/api/x/y"), true);
    assert.equal(globToRegExp("**/*.{png,jpg}").test("http://h/a/b.jpg"), true);
    assert.equal(globToRegExp("**/*.{png,jpg}").test("http://h/api/x"), false);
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

    const fallback = scanRouteMocking({ rootDir: appDir });
    assert.equal(fallback.growth.baseRef, "HEAD");
    assert.equal(fallback.ok, false);

    const cli = runCli(["--root", appDir, "--base", "main"]);
    assert.equal(cli.status, 1);
    assert.match(cli.stderr, /e2e-route-mocking-baseline-grew/);

    assert.equal(runCli(["--root", appDir, "--base", "no-such-ref"]).status, 2);
    assert.equal(runCli(["--root", appDir, "--base", "--exec=evil"]).status, 2);
  });

  it("growth check: while the lint is being introduced, growth is measured against HEAD", () => {
    const repo = createTempTree({});
    const appDir = join(repo, "app");
    writeTree(appDir, { [SPEC_REL]: CLEAN_SPEC });
    gitIn(repo, ["init", "-q", "-b", "main"]);
    gitIn(repo, ["add", "."]);
    gitIn(repo, ["commit", "-q", "-m", "before lint"]);
    gitIn(repo, ["checkout", "-q", "-b", "feature"]);
    writeTree(appDir, {
      [DEFAULT_BASELINE_REL]: "",
      "scripts/lint-e2e-route-mocking.mjs": readFileSync(SCRIPT_PATH, "utf8"),
    });
    const introduced = scanRouteMocking({ rootDir: appDir, growthBase: "main" });
    assert.equal(introduced.ok, true);
    assert.equal(introduced.growth.mode, "introduced");

    gitIn(repo, ["add", "."]);
    gitIn(repo, ["commit", "-q", "-m", "add lint"]);
    writeTree(appDir, { [SPEC_REL]: MOCKED_SPEC });
    writeTree(appDir, {
      [DEFAULT_BASELINE_REL]: formatBaseline(scanRouteMocking({ rootDir: appDir }).occurrences),
    });
    const grew = scanRouteMocking({ rootDir: appDir, growthBase: "main" });
    assert.equal(grew.growth.mode, "git");
    assert.equal(grew.growth.baseRef, "HEAD");
    assert.deepEqual(rulesOf(grew), [
      ROUTE_MOCKING_RULES.BASELINE_GREW,
      ROUTE_MOCKING_RULES.BASELINE_GREW,
    ]);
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

  it("audits the real repo: the 7 legacy /api/ interceptions are listed and nothing new exists", () => {
    const report = scanRouteMocking({ rootDir: APP_ROOT });
    assert.deepEqual(report.violations, []);
    assert.equal(report.ok, true);
    assert.equal(report.occurrences.length, 7);
    assert.equal(report.baseline.entries, 7);
    assert.ok(report.scannedFiles > 30);
    assert.ok(
      report.occurrences.some(
        (o) =>
          o.file === "apps/web/e2e/web-qa-full-scenarios.spec.ts" &&
          o.key === 'page.route("**/api/af/incidents**")',
      ),
    );
  });
});
