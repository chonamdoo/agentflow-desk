import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import {
  findUnreferencedInternalExports,
  runAntiSlopLint,
  scanSourceForAntiSlop,
} from "./lint-anti-slop.mjs";

describe("lint-anti-slop", () => {
  it("rejects static imports from extensions/ext-mcp-* in core", () => {
    const violations = scanSourceForAntiSlop(
      "app/apps/server/src/mcp/endpoint.ts",
      'import { runTasks } from "../../../../extensions/ext-mcp-tasks/index.js";\n',
    );
    expect(violations.map((v) => v.rule)).toContain("no-static-extension-import");
  });

  it("rejects timers and per-tick allocations or sorts in *.hot.ts modules", () => {
    const violations = scanSourceForAntiSlop(
      "app/apps/server/src/bots/board/projector.hot.ts",
      [
        "export function tick(items: string[]) {",
        "  setInterval(() => {}, 1000);",
        "  const seen = new Set<string>(items);",
        "  return [...seen].sort();",
        "}",
      ].join("\n"),
    );
    const rules = violations.map((v) => v.rule);
    expect(rules).toContain("hot-path-no-timers");
    expect(rules).toContain("hot-path-no-per-tick-alloc-or-sort");
  });

  it("rejects inspiration names, banners, suppressions, silent void catches, and stub ok:true returns across runtime and UI paths", () => {
    const runtimeViolations = scanSourceForAntiSlop(
      "app/apps/server/src/bots/runtime/bot-live-run.ts",
      [
        "// === banner ===",
        "const label = 'paseo style';",
        "// biome-ignore lint/suspicious/noExplicitAny: excuse",
        "try { work(); } catch {}",
        "try { work(); } catch (err) { void err; }",
        "export function fakeHandler() { return { ok: true }; }",
      ].join("\n"),
    );
    const runtimeRules = runtimeViolations.map((v) => v.rule);
    expect(runtimeRules).toContain("no-inspiration-names");
    expect(runtimeRules).toContain("p5-no-slop-comments-or-empty-catch");
    expect(runtimeRules).toContain("no-silent-catch");
    expect(runtimeRules).toContain("no-stub-ok-true");

    const uiViolations = scanSourceForAntiSlop(
      "app/apps/web/src/components/bots/bot-workspace.tsx",
      "try { load(); } catch (err) { void err; }\nexport function stub() { return { ok: true }; }\n",
      { strict: true },
    );
    const uiRules = uiViolations.map((v) => v.rule);
    expect(uiRules).toContain("no-silent-catch");
    expect(uiRules).toContain("no-stub-ok-true");
  });

  it("rejects unreferenced internal exports in modified or new modules", () => {
    const strictMap = new Map([
      [
        "app/apps/server/src/bots/p45-wiring/adapters.ts",
        [
          "export function deadInternalHelper() { return 42; }",
          "export function usedInternalHelper() { return 7; }",
        ].join("\n"),
      ],
    ]);
    const allMap = new Map([
      ...strictMap,
      [
        "app/apps/server/src/bots/p45-wiring/run-driver.ts",
        "import { usedInternalHelper } from './adapters';\nconsole.log(usedInternalHelper());\n",
      ],
    ]);
    const violations = findUnreferencedInternalExports(strictMap, allMap);
    expect(violations).toHaveLength(1);
    expect(violations[0]?.rule).toBe("no-unreferenced-internal-export");
    expect(violations[0]?.snippet).toContain("deadInternalHelper");
  });

  it("rejects forbidden primary UI tokens outside diagnostics drawer while permitting them inside diagnostics drawer", () => {
    for (const filePath of [
      "app/apps/web/src/components/bots/work-board.tsx",
      "app/apps/web/src/components/bots/bot-workspace.tsx",
      "app/apps/web/src/components/bots/bot-create-modal.tsx",
      "app/apps/web/src/components/bots/bot-pack-gallery.tsx",
      "app/apps/web/src/components/bots/p45-pages/BotPackInstallerModal.tsx",
      "app/apps/web/src/routes/bots.tsx",
    ]) {
      const primary = scanSourceForAntiSlop(
        filePath,
        "export function View() { return <div>L0 InputArbiter Arbiter Inert SOUL SHA-256</div>; }\n",
      );
      expect(primary.map((v) => v.rule)).toContain("no-primary-ui-forbidden-tokens");
    }

    const drawer = scanSourceForAntiSlop(
      "app/apps/web/src/components/bots/diagnostics-drawer.tsx",
      "export function DiagnosticsDrawer() { return <div>L0 InputArbiter Arbiter SOUL SHA-256</div>; }\n",
    );
    expect(drawer).toEqual([]);
  });

  it("enforces no-silent-catch on subscriptions/fsm.ts even without strict mode", () => {
    const violations = scanSourceForAntiSlop(
      "app/apps/server/src/bots/subscriptions/fsm.ts",
      "export function step() { try { return 1; } catch {} }\n",
    );
    expect(violations.map((v) => v.rule)).toContain("no-silent-catch");
  });

  it("fails closed when the base main ref is missing", () => {
    const repoRoot = mkdtempSync(join(tmpdir(), "anti-slop-missing-main-"));
    try {
      const git = (args) =>
        execFileSync("git", args, {
          cwd: repoRoot,
          env: {
            ...process.env,
            GIT_AUTHOR_NAME: "Test",
            GIT_AUTHOR_EMAIL: "test@example.com",
            GIT_COMMITTER_NAME: "Test",
            GIT_COMMITTER_EMAIL: "test@example.com",
          },
          stdio: ["ignore", "pipe", "pipe"],
        });
      git(["init", "-b", "trunk"]);
      mkdirSync(join(repoRoot, "app/apps/web/src/components/bots"), { recursive: true });
      writeFileSync(
        join(repoRoot, "app/apps/web/src/components/bots/panel.tsx"),
        "export function Panel() { return <div>clean</div>; }\n",
        "utf8",
      );
      git(["add", "."]);
      git(["commit", "-m", "base"]);

      expect(() => runAntiSlopLint({ repoRoot })).toThrow(/merge-base/i);
    } finally {
      rmSync(repoRoot, { recursive: true, force: true });
    }
  });

  it("enforces strict anti-slop checks against committed branch diff main...HEAD on a clean checkout", () => {
    const repoRoot = mkdtempSync(join(tmpdir(), "anti-slop-branch-diff-"));
    try {
      const git = (args) =>
        execFileSync("git", args, {
          cwd: repoRoot,
          env: {
            ...process.env,
            GIT_AUTHOR_NAME: "Test",
            GIT_AUTHOR_EMAIL: "test@example.com",
            GIT_COMMITTER_NAME: "Test",
            GIT_COMMITTER_EMAIL: "test@example.com",
          },
          stdio: ["ignore", "pipe", "pipe"],
        });
      git(["init", "-b", "main"]);
      mkdirSync(join(repoRoot, "app/apps/web/src/components/bots"), { recursive: true });
      const targetFile = join(repoRoot, "app/apps/web/src/components/bots/panel.tsx");
      writeFileSync(targetFile, "export function Panel() { return <div>clean</div>; }\n", "utf8");
      git(["add", "."]);
      git(["commit", "-m", "base"]);
      git(["checkout", "-b", "feature/slop-check"]);
      writeFileSync(
        targetFile,
        [
          "export function deadBranchExport() { return { ok: true }; }",
          "export function Panel() {",
          "  try { work(); } catch (err) { void err; }",
          "  return <div>updated</div>;",
          "}",
        ].join("\n"),
        "utf8",
      );
      git(["add", "."]);
      git(["commit", "-m", "commit slop"]);

      const result = runAntiSlopLint({ repoRoot });
      const rules = result.violations.map((v) => v.rule);
      expect(rules).toContain("no-stub-ok-true");
      expect(rules).toContain("no-silent-catch");
      expect(rules).toContain("no-unreferenced-internal-export");
    } finally {
      rmSync(repoRoot, { recursive: true, force: true });
    }
  });
});
