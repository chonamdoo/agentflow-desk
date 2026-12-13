import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { cleanup, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { AmbientStatusFooter, AmbientTopBar } from "@/components/shell/ambient-bar";
import { rowActive, rowBase } from "@/components/shell/sidebar/nav-row";
import { createMockClient } from "@/lib/api/mock";
import { SIDEBAR } from "@/stores/layout";
import { renderWithClient } from "./utils";

const WEB_ROOT = resolve(import.meta.dirname, "..");

afterEach(() => {
  cleanup();
});

describe("e810204d4 web common shell and global palette SSOT alignment", () => {
  it("defines exact e810204d4 light, dark, and mobile palette, typography, focus, and shell tokens", () => {
    const css = readFileSync(resolve(WEB_ROOT, "src/index.css"), "utf8");

    for (const token of [
      "--paper: #fcfbfd;",
      "--rail: #f4f3f8;",
      "--ink: #222031;",
      "--e810-accent: #6442ba;",
      "--wash: #ebe5fd;",
      "--on-wash: #4c2e86;",
      "--action: #6745bf;",
      "--primary: #6745bf;",
      "--line: #dfdfe8;",
      "--halt-bg: #ffeae9;",
      "--halt-ink: #b93124;",
      "--paper: #1c1b22;",
      "--rail: #22212a;",
      "--s1: #282731;",
      "--soft: #353440;",
      "--ink: #f4f2fa;",
      "--e810-accent: #c5adff;",
      "--wash: #42365e;",
      "--on-wash: #e5d9ff;",
      "--action: #b69af8;",
      "--primary: #b69af8;",
      "--line: #3d3b49;",
      "--halt-bg: #482b32;",
      "--halt-ink: #ffb4b7;",
      "--paper: #f5f4fa;",
      "--paper: #1b1a21;",
      "--line: #393741;",
      "--line: #dedbe9;",
      "--t-body: 15px;",
      "letter-spacing: -0.022em;",
      "outline: 2px solid var(--ring);",
    ]) {
      expect(css).toContain(token);
    }

    const appShell = readFileSync(resolve(WEB_ROOT, "src/components/shell/app-shell.tsx"), "utf8");
    expect(appShell).toContain('data-e810-shell="true"');
  });

  it("aligns sidebar default width, NavRow active wash, AmbientTopBar 56px height, and AmbientStatusFooter 30px height", async () => {
    expect(SIDEBAR.default).toBe(236);
    expect(SIDEBAR.min).toBe(220);
    expect(SIDEBAR.max).toBe(420);

    expect(rowBase).toContain("min-h-[39px]");
    expect(rowBase).toContain("pointer-coarse:min-h-11");
    expect(rowBase).toContain("rounded-[11px]");
    expect(rowBase).toContain("text-[14px]");
    expect(rowActive).toContain("bg-[var(--wash)]");
    expect(rowActive).toContain("text-[var(--on-wash)]");

    renderWithClient(
      <>
        <AmbientTopBar enableLiveEstopStatus={false} />
        <AmbientStatusFooter />
      </>,
      createMockClient(),
      { withRouter: true },
    );

    const topbar = await screen.findByTestId("ambient-bar");
    expect(topbar.className).toContain("sm:h-14");
    expect(topbar.className).toContain("bg-[var(--bg)]");
    expect(topbar.className).toContain("border-[var(--line)]");

    const estop = screen.getByTestId("ambient-estop-btn");
    expect(estop.className).toContain("bg-[var(--halt-bg)]");
    expect(estop.className).toContain("text-[var(--halt-ink)]");

    const footer = screen.getByTestId("ambient-footer");
    expect(footer.className).toContain("h-[30px]");
  });
});
