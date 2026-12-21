import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { type Session, SessionUsage, type UpdateStatus } from "@codeden/contracts";
import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { compile } from "tailwindcss";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ComposerToolbar } from "@/components/composer/composer-frame";
import { ComposerContextToolsButton } from "@/components/composer/context-window";
import { SidebarUpdateNotice } from "@/components/shell/sidebar/sidebar-update-notice";
import { ThreadHeader } from "@/components/thread/thread-header";
import { mockUsageApi } from "@/components/usage/mock-data";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { useUpdateNoticeStore } from "@/lib/web-update-policy";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const WEB_ROOT = resolve(import.meta.dirname, "..");
const INDEX_CSS_PATH = resolve(WEB_ROOT, "src/index.css");
const TOUCH_TARGETS_CSS_PATH = resolve(WEB_ROOT, "src/touch-targets.css");
const GENERATED_TOKENS_CSS_PATH = resolve(WEB_ROOT, "src/styles/generated-tokens.css");
const VOICE_COMPOSER_CSS_PATH = resolve(WEB_ROOT, "src/styles/voice-composer.css");
const PM_START_CSS_PATH = resolve(WEB_ROOT, "src/routes/pm-start.css");

function extractBalancedBlocks(css: string, header: string): string[] {
  const blocks: string[] = [];
  let cursor = 0;
  while (cursor < css.length) {
    const start = css.indexOf(header, cursor);
    if (start === -1) break;
    const open = css.indexOf("{", start + header.length);
    if (open === -1) break;
    let depth = 1;
    let end = open + 1;
    while (end < css.length && depth > 0) {
      const ch = css[end];
      if (ch === "{") depth += 1;
      else if (ch === "}") depth -= 1;
      end += 1;
    }
    blocks.push(css.slice(open + 1, end - 1));
    cursor = end;
  }
  return blocks;
}

function makeAvailableUpdateStatus(): UpdateStatus {
  return {
    current: "0.7.14",
    latest: "0.7.15",
    updateAvailable: true,
    enabled: true,
    mode: "notify",
    checkedAt: "2026-12-16T00:00:00.000Z",
    error: null,
    command: "npm i -g agentflow-desk@latest",
    source: "packaged",
    state: "idle",
    target: null,
    progress: null,
    installError: null,
    canRestart: false,
    restartCommand: "agentflow-desk",
    installed: [],
    rollbackTo: null,
    canRollback: false,
    warning: null,
  };
}

function makeForkedSession(): Session {
  return makeSession({
    id: "s-forked",
    projectId: "p-storefront",
    role: "agent",
    status: "idle",
    provider: "claude",
    model: "opus",
    purpose: "Check coarse touch targets",
    workKey: "issue:1456",
    branch: "feat/touch-targets",
    forkedFrom: {
      sessionId: "s-origin",
      checkpoint: null,
    },
  });
}

beforeEach(() => {
  localStorage.clear();
  act(() => {
    useLocaleStore.getState().setLanguage("en");
    useUpdateNoticeStore.setState({
      deferredVersion: null,
      lastSuccess: null,
      checkFailure: null,
    });
  });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("web coarse touch targets single SSOT and mouse size guards (#1456)", () => {
  it("keeps coarse minimums only in touch-targets.css without shrinking larger utilities", async () => {
    const indexCss = readFileSync(INDEX_CSS_PATH, "utf8");
    const touchCss = readFileSync(TOUCH_TARGETS_CSS_PATH, "utf8");
    const tokensCss = readFileSync(GENERATED_TOKENS_CSS_PATH, "utf8");
    const voiceCss = readFileSync(VOICE_COMPOSER_CSS_PATH, "utf8");
    const pmStartCss = readFileSync(PM_START_CSS_PATH, "utf8");

    expect(tokensCss).toContain("--sz-control-lg: 44px;");

    const indexCoarseBlocks = extractBalancedBlocks(indexCss, "@media (pointer: coarse)");
    expect(indexCoarseBlocks.length).toBeGreaterThan(0);
    for (const block of indexCoarseBlocks) {
      expect(block).not.toMatch(/\bmin-(?:height|width)\s*:/);
    }
    expect(indexCoarseBlocks.some((block) => block.includes("font-size: max(16px, 1em);"))).toBe(
      true,
    );

    expect(touchCss).not.toContain("calc(var(--s8u) - var(--s1u))");
    expect(touchCss).toContain("min-height: var(--sz-control-lg);");
    expect(touchCss).toContain("min-width: var(--sz-control-lg);");
    expect(touchCss).toContain('[data-slot="button"]:not([class*="min-h-"])');
    expect(touchCss).toContain('textarea:not([class*="min-h-"])');
    expect(touchCss).toContain('[data-variant][data-size^="icon"]:not([class*="min-w-"])');
    expect(touchCss).toContain('[data-touch-target="true"]:not([class*="min-h-"])');
    expect(touchCss).toContain('[data-touch-target="true"]:not([class*="min-w-"])');
    expect(touchCss).not.toContain(".message-shortcuts");
    expect(indexCss).not.toContain(".message-shortcuts");
    expect(indexCss).not.toContain("--composer-shortcut-tracking");
    expect(voiceCss).not.toContain(".message-shortcuts");
    expect(pmStartCss).not.toContain(".message-shortcuts");
    expect(touchCss).toContain(".set-exit");
    expect(touchCss).not.toContain(".set-footer");

    const tailwindEntry = resolve(WEB_ROOT, "node_modules/tailwindcss/index.css");
    const compiler = await compile('@import "tailwindcss";', {
      loadStylesheet: async () => ({
        path: tailwindEntry,
        base: resolve(WEB_ROOT, "node_modules/tailwindcss"),
        content: readFileSync(tailwindEntry, "utf8"),
      }),
    });
    const compiled = compiler.build([
      "h-6",
      "size-9",
      "min-h-16",
      "min-h-24",
      "pointer-coarse:min-h-[var(--sz-control-lg)]",
      "pointer-coarse:min-w-[var(--sz-control-lg)]",
      "pointer-coarse:size-[var(--sz-control-lg)]",
    ]);

    expect(compiled).toContain("@media (pointer: coarse)");
    expect(compiled).toContain("min-height: var(--sz-control-lg)");
    expect(compiled).toContain("min-width: var(--sz-control-lg)");
    expect(compiled).toContain("width: var(--sz-control-lg)");
    expect(compiled).toContain("height: var(--sz-control-lg)");
  });

  it("expands ThreadHeader fork link only on coarse pointers while keeping mouse h-6", async () => {
    renderWithClient(
      <ThreadHeader session={makeForkedSession()} running={false} />,
      createMockClient(),
      { withRouter: true },
    );

    const forkChip = await screen.findByTestId("thread-header-fork-chip");
    const classes = forkChip.className.split(/\s+/);
    expect(classes).toContain("h-6");
    expect(classes).toContain("pointer-coarse:min-h-[var(--sz-control-lg)]");
    expect(classes).toContain("pointer-coarse:min-w-[var(--sz-control-lg)]");
    expect(classes).not.toContain("min-h-11");
    expect(classes).not.toContain("min-w-11");
    expect(forkChip.getAttribute("data-touch-target")).toBe("true");

    const branchText = screen.getByText("feat/touch-targets");
    const branchChip = branchText.closest("span.rounded-full");
    expect(branchChip?.className.split(/\s+/)).toContain("h-6");
    expect(branchChip?.getAttribute("data-touch-target")).toBeNull();
  });

  it("expands compact SidebarUpdateNotice only on coarse pointers while keeping mouse size-9", async () => {
    const client = createMockClient();
    vi.spyOn(client, "getUpdates").mockResolvedValue(makeAvailableUpdateStatus());

    renderWithClient(<SidebarUpdateNotice compact webBundleVersion="0.7.14" />, client, {
      withRouter: true,
    });

    const railNotice = await screen.findByTestId("sidebar-rail-update-notice");
    const classes = railNotice.className.split(/\s+/);
    expect(classes).toContain("size-9");
    expect(classes).toContain("shrink-0");
    expect(classes).toContain("pointer-coarse:size-[var(--sz-control-lg)]");
    expect(classes).toContain("pointer-coarse:min-h-[var(--sz-control-lg)]");
    expect(classes).toContain("pointer-coarse:min-w-[var(--sz-control-lg)]");
    expect(classes).not.toContain("size-11");
    expect(classes).not.toContain("min-h-11");
    expect(classes).not.toContain("min-w-11");
    expect(railNotice.getAttribute("data-touch-target")).toBe("true");
    expect(classes).toContain("bg-[var(--tile-bg)]");
    expect(classes).toContain("text-[var(--tile-fg)]");
    expect(classes).toContain("focus-visible:outline-[var(--ring)]");
  });

  it("routes composer context through Input tools with keyboard open, usage details, Escape dismissal, and focus handling", async () => {
    vi.spyOn(mockUsageApi, "session").mockResolvedValue(
      SessionUsage.parse({
        sessionId: "bot:touch-1456",
        totals: {
          inputTokens: 40_000,
          outputTokens: 1_000,
          cacheReadTokens: 0,
          cacheWriteTokens: 0,
          reasoningTokens: 0,
          totalTokens: 41_000,
          costUsd: 0.1,
          resolvedCostUsd: 0.1,
          costStatus: "estimated",
          usageStatus: "observed",
          estimatedCostUsd: 0.1,
          unpricedTurns: 0,
          turns: 1,
          sessions: 1,
          cacheHitRate: null,
        },
        turns: 1,
        contextUsage: {
          model: "claude-sonnet-4-6",
          usageStatus: "observed",
          usedTokens: 40_000,
          remainingTokens: 160_000,
          contextWindowTokens: 200_000,
          usedPercent: 20,
          compaction: {
            owner: "provider",
            source: "provider_default",
            inheritedFrom: "provider",
            thresholdPercent: null,
            thresholdTokens: null,
            wouldTrigger: null,
            autoCompactCount: 0,
            manualCompactCount: 0,
            totalCompactCount: 0,
          },
        },
      }),
    );

    renderWithClient(
      <ComposerToolbar>
        <ComposerContextToolsButton
          source={{ usageSessionId: "bot:touch-1456", refreshKey: "ready" }}
          onAttach={vi.fn()}
        />
      </ComposerToolbar>,
    );

    const trigger = await screen.findByRole("button", { name: "Input tools" });
    expect(
      document.querySelector('.message-tools button[data-composer-picker="context"]'),
    ).toBeNull();
    expect(trigger.getAttribute("aria-haspopup")).toBe("menu");
    expect(trigger.getAttribute("aria-expanded")).toBe("false");

    trigger.focus();
    expect(document.activeElement).toBe(trigger);

    fireEvent.keyDown(trigger, { key: "Enter" });
    const menu = await screen.findByRole("menu");
    expect(trigger.getAttribute("aria-expanded")).toBe("true");
    const contextItem = await screen.findByRole("menuitem", { name: /Context .*20%/ });
    expect(contextItem.getAttribute("data-composer-picker")).toBe("context");

    fireEvent.keyDown(menu, { key: "Escape" });
    await waitFor(() => {
      expect(screen.queryByRole("menu")).toBeNull();
      expect(trigger.getAttribute("aria-expanded")).toBe("false");
      expect(document.activeElement).toBe(trigger);
    });

    fireEvent.keyDown(trigger, { key: "Enter" });
    const reopenedContextItem = await screen.findByRole("menuitem", { name: /Context .*20%/ });
    fireEvent.click(reopenedContextItem);
    const contextDialog = await screen.findByRole("dialog", { name: "Context" });
    expect((await screen.findByTestId("context-window-reading")).textContent).toContain(
      "40K / 200K tokens · 20%",
    );
    await waitFor(() => {
      expect(contextDialog.contains(document.activeElement)).toBe(true);
    });

    fireEvent.keyDown(contextDialog, { key: "Escape" });
    await waitFor(() => {
      expect(screen.queryByRole("dialog", { name: "Context" })).toBeNull();
      expect(screen.queryByTestId("context-window-reading")).toBeNull();
      expect(document.activeElement).toBe(trigger);
    });
  });
});
