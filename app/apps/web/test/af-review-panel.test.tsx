import type { AfBoardRunReview, AfReviewStatusResponse } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import {
  AfReviewPanel,
  AfRunReviewersView,
  formatAfReviewPreflightText,
  formatAfReviewStageSummary,
} from "@/components/af/af-review-panel";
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
  it("renders parallel chips, slots, hides unsupported effort, and refreshes status", async () => {
    const client = createMockClient();
    const baseUnits = makeStatus().units;
    const status = makeStatus({
      units: baseUnits.map((u) => (u.provider === "codex" ? { ...u, supportsEffort: false } : u)),
      supportsEffort: { claude: true, codex: false, agy: false },
    });
    const getSpy = vi.spyOn(client, "getAfReviewStatus").mockResolvedValue(status);
    const putSpy = vi.spyOn(client, "updateAfReviewConfig").mockResolvedValue({ ok: true, status });

    renderWithClient(<AfReviewPanel projectId="proj-1" />, client);

    expect((await screen.findByTestId("af-review-subscription-summary")).textContent).toContain(
      "쓸 수 있는 리뷰어 2",
    );
    expect(screen.getByTestId("af-review-panel").textContent).toContain(
      "이 프로젝트의 모든 워크플로에 적용",
    );
    expect(screen.getByTestId("af-review-parallel-1")).toBeTruthy();
    expect(screen.getByTestId("af-review-parallel-2")).toBeTruthy();
    expect(screen.getByTestId("af-review-slot-effort-claude")).toBeTruthy();
    expect(screen.queryByTestId("af-review-slot-effort-codex")).toBeNull();

    fireEvent.click(screen.getByTestId("af-review-refresh-status"));
    await waitFor(() => expect(getSpy).toHaveBeenCalledWith("proj-1", { refresh: true }));

    fireEvent.click(screen.getByRole("button", { name: "리뷰 설정 저장" }));
    await waitFor(() =>
      expect(putSpy).toHaveBeenCalledWith({
        projectId: "proj-1",
        slots: [
          { provider: "claude", model: "claude-sonnet-4-6", effort: "medium" },
          { provider: "codex", model: "gpt-5.4" },
        ],
        maxParallel: 2,
      }),
    );
  });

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

  it("shows degraded notice when afdesk/6 is missing", async () => {
    const client = createMockClient();
    vi.spyOn(client, "getAfReviewStatus").mockResolvedValue(
      makeStatus({
        supportsReviewConfig: false,
        degradedReason: "kit_too_old",
        usableCount: 0,
      }),
    );

    renderWithClient(<AfReviewPanel projectId="proj-1" />, client);
    await waitFor(() =>
      expect(screen.getByTestId("af-review-panel").textContent).toContain("af를 갱신해야 합니다"),
    );
  });

  it("renders board review slots and single-review badge independently of config (T-D5)", async () => {
    const review: AfBoardRunReview = {
      floor: "single",
      required: 1,
      max_parallel: 2,
      independence: "single",
      slots: [
        {
          reviewer: "claude",
          model_requested: "claude-sonnet-4-6",
          model_observed: "claude-sonnet-4-6",
          effort: "high",
          verdict: "approve",
          seq: 1,
        },
        {
          reviewer: "codex",
          model_requested: "gpt-5.4",
          model_observed: null,
          effort: "medium",
          verdict: "unavailable",
          seq: 2,
        },
      ],
    };
    renderWithClient(<AfRunReviewersView review={review} />);
    expect((await screen.findByTestId("af-run-review-independence")).textContent).toContain(
      "단일 리뷰",
    );
    expect(screen.getByTestId("af-run-reviewers").textContent).toContain(
      "codex gpt-5.4 (medium): unavailable",
    );
  });

  it("formats stage summaries and preflight warnings cleanly", () => {
    expect(formatAfReviewStageSummary(makeStatus())).toBe(
      "· 동시 2 · claude claude-sonnet-4-6 + codex gpt-5.4",
    );
    expect(formatAfReviewStageSummary(makeStatus({ floor: "single", usableCount: 1 }))).toBe(
      "· 단일 리뷰",
    );
    expect(
      formatAfReviewPreflightText({
        usableCount: 0,
        drift: "fewer",
        floor: "cross_provider",
        declared: { slots: [{ provider: "claude" }], maxParallel: 1 },
      }),
    ).toContain("리뷰어 없이 시작할까요?");
    expect(
      formatAfReviewPreflightText({
        usableCount: 1,
        drift: "fewer",
        floor: "cross_provider",
        declared: { slots: [{ provider: "claude" }, { provider: "codex" }], maxParallel: 2 },
      }),
    ).toBe("저장된 2개 중 1개만 쓸 수 있습니다.");
  });
});
