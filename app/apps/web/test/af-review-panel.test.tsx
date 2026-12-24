import type { AfReviewStatusResponse } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { AfReviewPanel } from "@/components/af/af-review-panel";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

function makeStatus(overrides: Partial<AfReviewStatusResponse> = {}): AfReviewStatusResponse {
  return {
    projectId: "proj-1",
    supportsReviewConfig: true,
    degradedReason: null,
    kitCapabilities: ["afdesk/1", "afdesk/6"],
    profile: "default",
    backend: "sandbox",
    floor: "cross_provider",
    required: 2,
    usableCount: 2,
    maxParallelCap: 2,
    recommendedMaxParallel: 2,
    drift: "none",
    declared: {
      slots: [
        { provider: "claude", model: "claude-sonnet-4-6", effort: "medium" },
        { provider: "codex", model: "gpt-5.4", effort: "high" },
      ],
      maxParallel: 2,
    },
    units: [
      {
        provider: "claude",
        pinned: true,
        version: "2.1.300",
        launcher: "/usr/local/bin/claude",
        credential: "host_session",
        loggedIn: true,
        loginExpiresAt: null,
        disabled: false,
        usable: true,
        reason: null,
        supportsEffort: true,
        accountCount: 1,
        accountLabels: ["Primary"],
      },
      {
        provider: "codex",
        pinned: true,
        version: "0.160.0",
        launcher: "/usr/local/bin/codex",
        credential: "seeded_login",
        loggedIn: true,
        loginExpiresAt: null,
        disabled: false,
        usable: true,
        reason: null,
        supportsEffort: true,
        accountCount: 1,
        accountLabels: ["Primary"],
      },
    ],
    availableModels: {
      claude: [
        { id: "claude-sonnet-4-6", label: "Sonnet 4.6", efforts: ["low", "medium", "high"] },
      ],
      codex: [{ id: "gpt-5.4", label: "GPT-5.4", efforts: ["medium", "high"] }],
    },
    supportsEffort: { claude: true, codex: true, agy: false },
    checkedAt: "2026-12-08T02:00:00Z",
    ...overrides,
  };
}

describe("AfReviewPanel", () => {
  it("hides parallel-2 chip when usableCount=1 and requires confirmation before setting single floor", async () => {
    const client = createMockClient();
    const baseUnits = makeStatus().units;
    const degraded = makeStatus({
      usableCount: 1,
      drift: "fewer",
      units: baseUnits.map((u) =>
        u.provider === "codex"
          ? {
              ...u,
              usable: false,
              loggedIn: false,
              reason: "logged_out",
            }
          : u,
      ),
    });
    vi.spyOn(client, "getAfReviewStatus").mockResolvedValue(degraded);
    const floorSpy = vi.spyOn(client, "setAfReviewFloor").mockResolvedValue({
      ok: true,
      status: { ...degraded, floor: "single", required: 1 },
    });

    renderWithClient(<AfReviewPanel projectId="proj-1" />, client);

    await screen.findByTestId("af-review-degraded-notice");
    expect(screen.queryByTestId("af-review-parallel-2")).toBeNull();

    fireEvent.click(screen.getByTestId("af-review-floor-toggle"));
    expect(floorSpy).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "확인" }));
    await waitFor(() =>
      expect(floorSpy).toHaveBeenCalledWith({
        projectId: "proj-1",
        floor: "single",
        confirm: true,
      }),
    );
  });
});
