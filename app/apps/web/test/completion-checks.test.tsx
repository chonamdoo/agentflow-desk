import { type Capabilities, Item, type Project } from "@codeden/contracts";
import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CompletionChecksSettings } from "@/components/project/completion-checks-settings";
import {
  CompletionCheckCard,
  completionCheckOf,
} from "@/components/thread/cards/completion-check-card";
import type { CodeDenClient } from "@/lib/api/client";
import type {
  CompletionChecksApi,
  ProjectCompletionChecksResponse,
} from "@/lib/api/completion-checks-api";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { buildTimeline } from "@/lib/transcript/timeline";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const PROJECT = {
  id: "p-checks",
  name: "Checks Demo",
  path: "/repo/checks",
} as Project;

function capabilitiesWith(state: "available" | "unavailable"): Capabilities {
  return {
    schema: 1,
    items: {
      "sessions.completion_checks":
        state === "available"
          ? { state: "available" }
          : { state: "unavailable", reason: "disabled" },
    },
  };
}

function makeClientWithChecks(
  checksApi: Partial<CompletionChecksApi>,
  opts: {
    capability?: "available" | "unavailable";
  } = {},
): CodeDenClient {
  const base = createMockClient();
  const caps = capabilitiesWith(opts.capability ?? "available");
  return {
    ...base,
    getSnapshot: async () => {
      const snap = await base.getSnapshot();
      return { ...snap, capabilities: caps };
    },
    completionChecks: {
      ...base.completionChecks,
      ...checksApi,
    },
  };
}

function seedCapabilities(
  queryClient: ReturnType<typeof renderWithClient>["queryClient"],
  state: "available" | "unavailable",
) {
  queryClient.setQueryData(snapshotKey, {
    capabilities: capabilitiesWith(state),
  });
}

function renderSettings(client: CodeDenClient, state: "available" | "unavailable" = "available") {
  const view = renderWithClient(<CompletionChecksSettings project={PROJECT} />, client);
  seedCapabilities(view.queryClient, state);
  return view;
}

const initialLanguage = useLocaleStore.getState().language;

beforeEach(() => {
  useLocaleStore.setState({ language: "ko" });
  useConnectionStore.setState({ viewOnly: false });
});

afterEach(() => {
  cleanup();
  useLocaleStore.setState({ language: initialLanguage });
  useConnectionStore.setState({ viewOnly: false });
});

const SAMPLE_HASH = "a".repeat(64);
const UPDATED_HASH = "b".repeat(64);

function sampleResponse(
  overrides: Partial<ProjectCompletionChecksResponse> = {},
): ProjectCompletionChecksResponse {
  return {
    schema: 1,
    projectId: PROJECT.id,
    enabled: false,
    approval: { state: "not_approved", approvedHash: null, approvedAt: null },
    current: {
      source: ".codeden/project.json",
      hash: SAMPLE_HASH,
      checks: [{ index: 0, command: "pnpm test", timeoutSec: 600 }],
    },
    unavailableReason: null,
    maxReturns: 3,
    duplicateHookNotice: true,
    ...overrides,
  };
}

describe("CompletionChecksSettings (#2547)", () => {
  it("renders nothing when sessions.completion_checks capability is disabled", () => {
    const get = vi.fn(async () => sampleResponse());
    const client = makeClientWithChecks({ get }, { capability: "unavailable" });
    renderSettings(client, "unavailable");
    expect(screen.queryByTestId("completion-checks-settings")).toBeNull();
    expect(get).not.toHaveBeenCalled();
  });

  it("requires explicit command review before owner can approve and handles 409 command change", async () => {
    let calls = 0;
    const get = vi.fn(async () => {
      calls += 1;
      return sampleResponse(
        calls === 1
          ? {}
          : {
              current: {
                source: ".codeden/project.json",
                hash: UPDATED_HASH,
                checks: [{ index: 0, command: "pnpm test && pnpm build", timeoutSec: 600 }],
              },
              approval: { state: "changed", approvedHash: SAMPLE_HASH, approvedAt: null },
            },
      );
    });
    const put = vi
      .fn<CompletionChecksApi["put"]>()
      .mockRejectedValueOnce(
        new ApiRequestError(409, "completion_checks_changed", "commands changed"),
      )
      .mockResolvedValueOnce(
        sampleResponse({
          enabled: true,
          approval: {
            state: "approved",
            approvedHash: UPDATED_HASH,
            approvedAt: "2026-12-26T10:00:00Z",
          },
          current: {
            source: ".codeden/project.json",
            hash: UPDATED_HASH,
            checks: [{ index: 0, command: "pnpm test && pnpm build", timeoutSec: 600 }],
          },
        }),
      );

    renderSettings(makeClientWithChecks({ get, put }));

    await screen.findByTestId("completion-checks-duplicate-notice");
    expect(screen.getByTestId("completion-checks-duplicate-notice").textContent).toContain(
      "두 번 돌 수 있어요",
    );
    const enableBtn = screen.getByTestId("completion-checks-enable-btn") as HTMLButtonElement;
    expect(enableBtn.disabled).toBe(true);

    fireEvent.click(screen.getByTestId("completion-checks-confirm-checkbox"));
    expect(enableBtn.disabled).toBe(false);
    fireEvent.click(enableBtn);

    await waitFor(() => {
      expect(screen.getByTestId("completion-checks-error").textContent).toContain("다시 승인");
    });
    expect(put).toHaveBeenCalledWith(PROJECT.id, { enabled: true, approvedHash: SAMPLE_HASH });
    await screen.findByText("pnpm test && pnpm build");
    expect(screen.getByTestId("completion-checks-approval-state").textContent).toContain("재승인");
    expect(
      (screen.getByTestId("completion-checks-confirm-checkbox") as HTMLInputElement).checked,
    ).toBe(false);

    fireEvent.click(screen.getByTestId("completion-checks-confirm-checkbox"));
    fireEvent.click(screen.getByTestId("completion-checks-enable-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("completion-checks-approval-state").textContent).toContain(
        "승인됨",
      );
    });
    expect(put).toHaveBeenLastCalledWith(PROJECT.id, { enabled: true, approvedHash: UPDATED_HASH });
  });

  it("shows non-owner explanation and blocks enable on 403 owner_required", async () => {
    const get = vi
      .fn<CompletionChecksApi["get"]>()
      .mockRejectedValue(new ApiRequestError(403, "owner_required", "owner only"));
    renderSettings(makeClientWithChecks({ get }));
    const notice = await screen.findByTestId("completion-checks-owner-notice");
    expect(notice.textContent).toContain("소유자만");
  });

  it("falls back to DELETE revoke when turning off while capability returns 503", async () => {
    const get = vi.fn(async () =>
      sampleResponse({
        enabled: true,
        approval: {
          state: "approved",
          approvedHash: SAMPLE_HASH,
          approvedAt: "2026-12-26T10:00:00Z",
        },
      }),
    );
    const put = vi
      .fn<CompletionChecksApi["put"]>()
      .mockRejectedValue(new ApiRequestError(503, "capability_unavailable", "disabled"));
    const revoke = vi.fn<CompletionChecksApi["revoke"]>(async () => ({
      schema: 1,
      projectId: PROJECT.id,
      enabled: false,
      approval: { state: "not_approved", approvedHash: null, approvedAt: null },
    }));

    renderSettings(makeClientWithChecks({ get, put, revoke }));
    const disableBtn = await screen.findByTestId("completion-checks-disable-btn");
    fireEvent.click(disableBtn);
    await waitFor(() => expect(revoke).toHaveBeenCalledWith(PROJECT.id));
  });
});

describe("CompletionCheckCard & timeline deduplication (#2547)", () => {
  function parseCheckItem(overrides: Record<string, unknown> = {}) {
    const parsed = Item.parse({
      id: "cc_1",
      kind: "completion_check",
      chainId: "cc_1",
      sessionId: "s-cc",
      projectId: PROJECT.id,
      originTurnId: "t-1",
      state: "reported",
      status: "failed",
      reason: "limit_reached",
      stoppedBy: null,
      stopDetail: null,
      returnedCount: 3,
      maxReturns: 3,
      commandsHash: SAMPLE_HASH,
      failures: [{ index: 0, command: "pnpm test", exitCode: 1, timedOut: false }],
      autoTurnIds: ["t-2", "t-3", "t-4"],
      updatedAt: "2026-12-26T10:00:00Z",
      ...overrides,
    });
    if (parsed.kind !== "notice") throw new Error("expected notice wrapper");
    const data = completionCheckOf(parsed);
    if (!data) throw new Error("expected completion check payload");
    return { item: parsed, data };
  }

  it("hides card completely when capability is disabled", () => {
    const { item, data } = parseCheckItem();
    const view = renderWithClient(
      <CompletionCheckCard item={item} data={data} sessionId="s-cc" />,
      makeClientWithChecks({}, { capability: "unavailable" }),
    );
    seedCapabilities(view.queryClient, "unavailable");
    expect(screen.queryByTestId("completion-check-card")).toBeNull();
  });

  it("maps passed, failed, unknown state/status/reason safely and never renders unknown usage as 0", async () => {
    const failed = parseCheckItem();
    const v1 = renderWithClient(
      <CompletionCheckCard item={failed.item} data={failed.data} sessionId="s-cc" />,
      makeClientWithChecks({}),
    );
    seedCapabilities(v1.queryClient, "available");
    v1.queryClient.setQueryData(["usage", "session", "s-cc", null], {
      sessionId: "s-cc",
      billing: "unknown",
      turns: [],
      subagents: [],
      totals: {
        turns: 3,
        inputTokens: 0,
        outputTokens: 0,
        cacheReadTokens: 0,
        cacheWriteTokens: 0,
        costUsd: 0,
        costStatus: "unknown",
        usageStatus: "no_data",
        unpricedTurns: 3,
      },
      completionChecks: {
        turns: 3,
        unknownTurns: 3,
        usageStatus: "unknown",
        totals: null,
      },
    });
    expect((await screen.findByTestId("completion-check-status")).textContent).toBe("검사 실패");
    expect(screen.getByTestId("completion-check-returns").textContent).toContain("3/3회");
    expect(screen.getByTestId("completion-check-returns").textContent).toContain("자동 턴 3회");
    await waitFor(() => {
      expect(screen.getByTestId("completion-check-usage").textContent).toBe("사용량: 모름");
    });
    v1.unmount();

    const unknown = parseCheckItem({
      state: "future_state",
      status: "future_status",
      reason: "future_reason",
      stoppedBy: "future_stop",
      autoTurnIds: [],
      returnedCount: 0,
    });
    const v2 = renderWithClient(
      <CompletionCheckCard item={unknown.item} data={unknown.data} sessionId="s-cc" />,
      makeClientWithChecks({}),
    );
    seedCapabilities(v2.queryClient, "available");
    expect((await screen.findByTestId("completion-check-status")).textContent).toBe(
      "실행하지 못함",
    );
    expect(screen.getByTestId("completion-check-reason").textContent).toContain("future_reason");
    expect(screen.getByTestId("completion-check-reason").textContent).toContain("future_stop");
    v2.unmount();

    const passed = parseCheckItem({
      status: "passed",
      reason: null,
      failures: [],
      returnedCount: 1,
      autoTurnIds: ["t-2"],
    });
    const v3 = renderWithClient(
      <CompletionCheckCard item={passed.item} data={passed.data} sessionId="s-cc" />,
      makeClientWithChecks({}),
    );
    seedCapabilities(v3.queryClient, "available");
    expect((await screen.findByTestId("completion-check-status")).textContent).toBe("검사 통과");
  });

  it("deduplicates repeated completion_check updates sharing the same chainId in buildTimeline", () => {
    const first = parseCheckItem({ id: "cc_1_a", state: "check_running", status: null });
    const second = parseCheckItem({
      id: "cc_1_b",
      state: "reported",
      status: "passed",
      reason: null,
    });
    const rows = buildTimeline(
      {
        sessionId: "s-cc",
        seq: 2,
        title: null,
        model: null,
        earlierTurns: 0,
        rootThreadId: "th-1",
        threads: {
          "th-1": {
            id: "th-1",
            parentThreadId: null,
            parentItemId: null,
            title: null,
            agentType: null,
            turnIds: ["t-1"],
            itemIds: [first.item.id, second.item.id],
          },
        },
        turns: {
          "t-1": {
            id: "t-1",
            threadId: "th-1",
            status: "completed",
            error: null,
            startedAt: "2026-12-26T10:00:00Z",
            completedAt: "2026-12-26T10:01:00Z",
          },
        },
        items: {
          [first.item.id]: {
            item: first.item,
            threadId: "th-1",
            turnId: "t-1",
            position: 0,
          },
          [second.item.id]: {
            item: second.item,
            threadId: "th-1",
            turnId: "t-1",
            position: 1,
          },
        },
        usage: null,
      },
      "th-1",
    );
    const checkRows = rows.filter((row) => row.key === "cc:cc_1");
    expect(checkRows).toHaveLength(1);
    const only = checkRows[0];
    expect(only?.type).toBe("card");
    if (only?.type === "card" && only.item.kind === "notice") {
      expect(completionCheckOf(only.item)?.status).toBe("passed");
    }
  });
});
