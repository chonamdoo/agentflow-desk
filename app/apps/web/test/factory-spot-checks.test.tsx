import type { FactorySpotChecks, SpotCheckEntry } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { SpotChecksCard } from "@/components/factory/spot-checks-card";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

/** The factory panel's Spot-checks list (#380). */

const at = "2026-11-15T09:00:00.000Z";

const entry = (patch: Partial<SpotCheckEntry> = {}): SpotCheckEntry => ({
  itemId: "fw-8",
  title: "Sticky add-to-cart bar on mobile",
  pr: { number: 55, url: "https://github.com/acme/app/pull/55", state: "merged" },
  issue: null,
  check: {
    reason: "sampled",
    state: "pending",
    sampledAt: at,
    checkedAt: null,
    note: null,
    issue: null,
  },
  mergedAt: at,
  verdict: { verdict: "approve", summary: "Meets every criterion" },
  ...patch,
});

const spotChecks = (patch: Partial<FactorySpotChecks> = {}): FactorySpotChecks => ({
  percent: 10,
  outstanding: 1,
  checked30d: 7,
  problems30d: 1,
  pending: [entry()],
  recent: [
    entry({
      itemId: "fw-11",
      title: "Fix footer link contrast",
      check: {
        reason: "large_change",
        state: "problem",
        sampledAt: at,
        checkedAt: at,
        note: "The hover colour fails contrast too",
        issue: null,
      },
    }),
  ],
  ...patch,
});

describe("the Spot-checks card (#380)", () => {
  it("records Looks good, and a problem with its note and a follow-up issue", async () => {
    const client = createMockClient();
    const spotCheck = vi.fn<typeof client.factory.spotCheck>(async (_projectId, _itemId, req) => ({
      item: {
        spotCheck: { ...entry().check, state: req.verdict, note: req.note ?? null, checkedAt: at },
      },
      issueError: null,
    }));
    client.factory.spotCheck = spotCheck;
    renderWithClient(<SpotChecksCard projectId="p-app" spotChecks={spotChecks()} />, client, {
      withRouter: true,
    });
    const pending = await screen.findByTestId("spot-check-pending");
    fireEvent.click(within(pending).getByRole("button", { name: /Looks good/ }));
    await waitFor(() =>
      expect(spotCheck).toHaveBeenCalledWith("p-app", "fw-8", { verdict: "looks_good" }),
    );

    const found = within(pending).getByRole("button", { name: /Found a problem/ });
    // Enabled again once the first decision is recorded.
    await waitFor(() => expect((found as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(found);
    const record = await screen.findByRole("button", { name: "Record problem" });
    // A note is required.
    expect((record as HTMLButtonElement).disabled).toBe(true);
    fireEvent.change(screen.getByLabelText("What you found"), {
      target: { value: "  The bar covers the cookie banner  " },
    });
    fireEvent.click(record);
    await waitFor(() =>
      expect(spotCheck).toHaveBeenLastCalledWith("p-app", "fw-8", {
        verdict: "problem",
        note: "The bar covers the cookie banner",
        fileIssue: true,
      }),
    );
  });
});
