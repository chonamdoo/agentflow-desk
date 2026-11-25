import { describe, expect, it } from "vitest";
import { scanSourceForAntiSlop } from "./lint-anti-slop.mjs";

describe("lint-anti-slop", () => {
  it("rejects static imports from extensions/ext-mcp-* in core", () => {
    const violations = scanSourceForAntiSlop(
      "app/apps/server/src/mcp/endpoint.ts",
      'import { runTasks } from "../../../../extensions/ext-mcp-tasks/index.js";\n',
    );
    expect(violations.map((v) => v.rule)).toContain("no-static-extension-import");
  });

  it("rejects timers in *.hot.ts modules", () => {
    const violations = scanSourceForAntiSlop(
      "app/apps/server/src/bots/board/projector.hot.ts",
      "export function tick() { setInterval(() => {}, 1000); }\n",
    );
    expect(violations.map((v) => v.rule)).toContain("hot-path-no-timers");
  });

  it("rejects inspiration names, banners, suppressions, and empty catches in P5 scoped files", () => {
    const violations = scanSourceForAntiSlop(
      "app/apps/server/src/bots/mcp-tasks/runner.ts",
      [
        "// === banner ===",
        "const label = 'paseo style';",
        "// biome-ignore lint/suspicious/noExplicitAny: excuse",
        "try { work(); } catch {}",
      ].join("\n"),
    );
    const rules = violations.map((v) => v.rule);
    expect(rules).toContain("no-inspiration-names");
    expect(rules).toContain("p5-no-slop-comments-or-empty-catch");
    expect(violations.length).toBeGreaterThanOrEqual(4);
  });

  it("rejects forbidden primary UI tokens outside diagnostics drawer while permitting them inside diagnostics drawer", () => {
    const primary = scanSourceForAntiSlop(
      "app/apps/web/src/components/bots/work-board.tsx",
      "export function WorkBoard() { return <div>L0 Arbiter SOUL SHA-256</div>; }\n",
    );
    expect(primary.map((v) => v.rule)).toContain("no-primary-ui-forbidden-tokens");

    const drawer = scanSourceForAntiSlop(
      "app/apps/web/src/components/bots/diagnostics-drawer.tsx",
      "export function DiagnosticsDrawer() { return <div>L0 Arbiter SOUL SHA-256</div>; }\n",
    );
    expect(drawer).toEqual([]);
  });
});
