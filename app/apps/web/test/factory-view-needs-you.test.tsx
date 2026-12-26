import {
  type FactoryItem,
  FactoryLimits,
  FactoryStatus,
  type FactoryWorkItem,
} from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { FactoryGuideHost } from "@/components/factory/factory-guide-host";
import { FactoryGuideLink } from "@/components/factory/factory-guide-triggers";
import { BayCardView } from "@/components/factory-view/floor/cards";
import { PipelineBoard } from "@/components/factory-view/pipeline-board";
import { repairBay } from "@/components/factory-view/scene/repair-bay";
import { viewPipeline } from "@/components/factory-view/stages";
import { createMockClient } from "@/lib/api/mock";
import { GUIDE_ANCHOR } from "@/lib/factory-guide-anchors";
import { useFactoryGuideStore } from "@/stores/factory-guide";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

let failGuideLoad = false;

vi.mock("@/components/factory/factory-guide", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/components/factory/factory-guide")>();
  return {
    get FactoryGuideSheet() {
      if (failGuideLoad) {
        throw new TypeError("Failed to fetch dynamically imported module: factory-guide");
      }
      return actual.FactoryGuideSheet;
    },
  };
});

/**
 * Issue #265: the "Needs you" lane showed three failed cards while the header said "0 need you",
 * and its cards offered nothing to do. The lane and the header count the same thing, and each
 * card says what is needed and offers the action.
 */

const NOW = new Date(2026, 10, 14, 15, 0, 0).getTime();
const minutesAgo = (m: number) => new Date(NOW - m * 60_000).toISOString();

function w(id: string, n: number, patch: Partial<FactoryWorkItem>): FactoryWorkItem {
  return {
    id,
    title: `Item ${n}`,
    workKey: `issue:${n}`,
    issue: { number: n, url: `https://github.com/acme/shop/issues/${n}` },
    pr: null,
    score: null,
    sessionId: null,
    reviewerSessionId: null,
    activeSessionId: null,
    stage: "failed",
    step: "stopped",
    type: "bug",
    trust: "trusted",
    author: "octocat",
    source: "issue",
    specApproval: null,
    attempts: 0,
    reason: "The builder session stopped without a pull request",
    note: null,
    failureKind: "checks",
    stepSince: minutesAgo(60),
    mergedAt: null,
    finishedAt: minutesAgo(60),
    checks: null,
    ownedPr: null,
    recovering: false,
    cost: null,
    updatedAt: minutesAgo(60),
    ...patch,
  };
}

function status(recent: FactoryWorkItem[]): FactoryStatus {
  return FactoryStatus.parse({
    projectId: "p1",
    mode: "software_factory",
    experimental: true,
    loopState: "idle",
    pausedReason: null,
    killSwitch: false,
    globalKillSwitch: false,
    limits: FactoryLimits.parse({ dailyBudget: { usd: 20 } }),
    tuning: {},
    spendToday: { usd: 0, tokens: 0 },
    mergesToday: 0,
    consecutiveFailures: 0,
    activeSessions: 0,
    backlog: [],
    inProgress: [],
    mergeChecks: [],
    recent,
    visionExists: true,
    lastDigest: null,
    lastTickAt: null,
  });
}

// The three cards of the report: two builders stopped, one finished, none with a PR.

const prRef = (n: number) => ({
  number: n,
  url: `https://github.com/acme/shop/pull/${n}`,
  state: "open" as const,
});

// One card of each kind that waits on a person, and one the factory recovers by itself.
const variants = status([
  w("escalated", 1, { stage: "escalated", step: "merge", pr: prRef(11), ownedPr: prRef(11) }),
  w("rounds", 2, { attempts: 3, pr: prRef(12), ownedPr: prRef(12) }),
  w("no-pr", 3, {}),
  w("asking", 4, {
    stage: "building",
    step: "implement",
    activeSessionId: "s4",
    failureKind: null,
    reason: null,
    finishedAt: null,
  }),
  w("recovering", 5, { failureKind: "infrastructure", recovering: true }),
  // A feature whose spec waits for approval (#363).
  w("spec", 6, {
    stage: "building",
    step: "analyze",
    type: "feature",
    specApproval: "pending",
    failureKind: null,
    reason: null,
    finishedAt: null,
  }),
]);
const asking = new Map([["s4", { status: "waiting" as const, progress: null }]]);

describe("the Factory view's needs-you lane (#265)", () => {
  it("gives every kind of card its button, and the buttons act in place", async () => {
    useLocaleStore.getState().setLanguage("en");
    const client = createMockClient();
    const retry = vi.spyOn(client.factory, "retry").mockResolvedValue({} as FactoryItem);
    const dismiss = vi.spyOn(client.factory, "dismiss").mockResolvedValue({} as FactoryItem);
    const p = viewPipeline(variants, asking, NOW);
    renderWithClient(
      <PipelineBoard f={variants} pipeline={p} now={NOW} onOpen={() => {}} />,
      client,
      { withRouter: true },
    );
    const lane = await screen.findByTestId("factory-view-needs-you");
    const need = (kind: string) =>
      within(lane)
        .getAllByTestId("factory-view-need")
        .find((n) => n.dataset.need === kind) as HTMLElement;
    expect(within(need("merge")).getByRole("button", { name: /open pr/i })).toBeTruthy();
    expect(within(need("retry")).getByRole("button", { name: "Retry #2" })).toBeTruthy();
    expect(within(need("retry")).queryByRole("button", { name: /dismiss/i })).toBeNull();
    expect(
      within(need("answer"))
        .getByRole("link", { name: /answer/i })
        .getAttribute("href"),
    ).toBe("/sessions/s4");
    expect(
      within(need("approve_spec"))
        .getByRole("link", { name: /review the spec/i })
        .getAttribute("href"),
    ).toBe("/projects/p1/factory/spec");
    fireEvent.click(within(need("retry_or_dismiss")).getByRole("button", { name: "Dismiss #3" }));
    await waitFor(() => expect(dismiss).toHaveBeenCalledWith("p1", "no-pr"));
    fireEvent.click(within(need("retry")).getByRole("button", { name: "Retry #2" }));
    await waitFor(() => expect(retry).toHaveBeenCalledWith("p1", "rounds", {}));
  });

  it("loads the guide lazily on link click, recovers after a chunk failure, scrolls to the section, and restores focus on Escape", async () => {
    const originalScrollIntoView = Element.prototype.scrollIntoView;
    const scrollIntoView = vi.fn();
    Element.prototype.scrollIntoView = scrollIntoView;
    const client = createMockClient();
    failGuideLoad = true;
    useFactoryGuideStore.setState({ open: false, section: null, opener: null });
    try {
      renderWithClient(
        <>
          <FactoryGuideLink section={GUIDE_ANCHOR.needsYou}>Guide</FactoryGuideLink>
          <FactoryGuideHost />
        </>,
        client,
      );
      const link = screen.getByTestId("factory-guide-link");
      link.focus();
      fireEvent.click(link);

      const errorSheet = await screen.findByTestId("factory-guide-error");
      expect(within(errorSheet).getByRole("alert")).toBeTruthy();

      fireEvent.keyDown(errorSheet, { key: "Escape" });
      await waitFor(() => expect(screen.queryByTestId("factory-guide-error")).toBeNull());
      await waitFor(() => expect(document.activeElement).toBe(link));

      failGuideLoad = false;
      fireEvent.click(link);

      const sheet = await screen.findByTestId("factory-guide");
      await waitFor(() => expect(scrollIntoView).toHaveBeenCalled());
      expect(scrollIntoView.mock.contexts[0]).toBe(
        document.getElementById(`factory-guide-${GUIDE_ANCHOR.needsYou}`),
      );

      fireEvent.keyDown(sheet, { key: "Escape" });
      await waitFor(() => expect(screen.queryByTestId("factory-guide")).toBeNull());
      await waitFor(() => expect(document.activeElement).toBe(link));
    } finally {
      failGuideLoad = false;
      Element.prototype.scrollIntoView = originalScrollIntoView;
      useFactoryGuideStore.setState({ open: false, section: null, opener: null });
    }
  });

  it("shows Retry alongside Open PR on escalated items only when heldRetry is set", async () => {
    const client = createMockClient();
    const retry = vi.spyOn(client.factory, "retry").mockResolvedValue({} as FactoryItem);
    const s = status([
      w("held-rereview", 7, {
        stage: "escalated",
        step: "merge",
        pr: prRef(17),
        ownedPr: prRef(17),
        heldRetry: "rereview",
      }),
      w("held-no-retry", 8, {
        stage: "escalated",
        step: "merge",
        pr: prRef(18),
        ownedPr: prRef(18),
      }),
    ]);
    const p = viewPipeline(s, new Map(), NOW);
    renderWithClient(<PipelineBoard f={s} pipeline={p} now={NOW} onOpen={() => {}} />, client, {
      withRouter: true,
    });
    const lane = await screen.findByTestId("factory-view-needs-you");
    const cards = within(lane).getAllByTestId("factory-view-need");
    const rereviewCard = cards.find((n) => n.textContent?.includes("PR #17")) as HTMLElement;
    const noRetryCard = cards.find((n) => n.textContent?.includes("PR #18")) as HTMLElement;
    expect(within(rereviewCard).getByRole("button", { name: /open pr/i })).toBeTruthy();
    const retryButton = within(rereviewCard).getByRole("button", { name: "Retry #7" });
    expect(retryButton).toBeTruthy();
    expect(within(noRetryCard).getByRole("button", { name: /open pr/i })).toBeTruthy();
    expect(within(noRetryCard).queryByRole("button", { name: /retry/i })).toBeNull();
    fireEvent.click(retryButton);
    await waitFor(() => expect(retry).toHaveBeenCalledWith("p1", "held-rereview", {}));
  });
});

describe("the Factory floor repair bay card", () => {
  it("shows Retry alongside Open PR for escalated items only when heldRetry is set", async () => {
    const client = createMockClient();
    const retry = vi.spyOn(client.factory, "retry").mockResolvedValue({} as FactoryItem);
    const s = status([
      w("held-rereview", 7, {
        stage: "escalated",
        step: "merge",
        pr: prRef(17),
        ownedPr: prRef(17),
        heldRetry: "rereview",
      }),
      w("held-no-retry", 8, {
        stage: "escalated",
        step: "merge",
        pr: prRef(18),
        ownedPr: prRef(18),
      }),
    ]);
    const [crate] = repairBay(viewPipeline(s, new Map(), NOW));
    expect(crate?.kind).toBe("merge");
    expect(crate?.entries.map((e) => e.action)).toEqual(["open_pr", "open_pr"]);
    if (!crate) return;
    renderWithClient(
      <BayCardView
        crate={crate}
        projectId="p1"
        onEnter={() => {}}
        onLeave={() => {}}
        onOpen={() => {}}
      />,
      client,
    );
    const entries = screen.getAllByTestId("factory-view-floor-bay-entry");
    const rereviewEntry = entries.find((el) => el.textContent?.includes("#7"));
    const noRetryEntry = entries.find((el) => el.textContent?.includes("#8"));
    expect(rereviewEntry).toBeDefined();
    expect(noRetryEntry).toBeDefined();
    if (!rereviewEntry || !noRetryEntry) return;
    expect(within(rereviewEntry).getByRole("button", { name: "Open PR #17" })).toBeTruthy();
    const retryButton = within(rereviewEntry).getByRole("button", { name: "Retry #7" });
    expect(retryButton).toBeTruthy();
    expect(within(noRetryEntry).getByRole("button", { name: /open pr/i })).toBeTruthy();
    expect(within(noRetryEntry).queryByRole("button", { name: /retry/i })).toBeNull();
    fireEvent.click(retryButton);
    await waitFor(() => expect(retry).toHaveBeenCalledWith("p1", "held-rereview", {}));
  });
});
