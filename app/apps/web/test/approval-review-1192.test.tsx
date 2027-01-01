import {
  type InboxItem,
  type ItemOf,
  type JsonValue,
  type SessionToolApprovalRecord,
  SessionToolApprovalRecordSchema,
  type Snapshot,
  type ToolApprovalKind,
  type ToolApprovalTargetCell,
  type UiServerMessage,
} from "@codeden/contracts";
import { QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  ApprovalReviewDetail,
  buildApprovalScopeKey,
  dedupeApprovalInboxItems,
  extractApprovalEvidence,
  isDistinctFileVersion,
  prioritizeActionableItems,
  resolveSafeApprovalTarget,
  shouldDeferSuggestionsForDraft,
} from "@/components/inbox/approval-review-detail";
import { ApprovalCard } from "@/components/thread/cards/approval-card";
import { SessionToolApprovalsList } from "@/components/thread/session-tool-approvals";
import { TooltipProvider } from "@/components/ui/tooltip";
import * as apiMod from "@/lib/api";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { startRealtime } from "@/lib/realtime";
import { sessionToolApprovalsKey, toApprovalRequestItem } from "@/lib/tool-approvals";
import { useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { liveClient } from "./support/realtime";
import { renderWithClient } from "./utils";

function makeInboxApproval(overrides: Partial<InboxItem> = {}): InboxItem {
  return {
    id: "in-1",
    kind: "approval",
    status: "open",
    priority: "high",
    notify: "needs_you",
    title: "파일 변경 승인 요청",
    body: null,
    projectId: "proj-1",
    sessionId: "sess-1",
    threadId: "th-1",
    itemId: "item-1",
    requestId: "req-1",
    issue: null,
    pr: null,
    automationRunId: null,
    createdAt: "2026-12-14T20:00:00Z",
    updatedAt: "2026-12-14T20:00:01Z",
    resolvedAt: null,
    resolution: null,
    ...overrides,
  };
}

function makeFileApprovalItem(
  overrides: Partial<ItemOf<"approval_request">> = {},
): ItemOf<"approval_request"> {
  return {
    id: "item-file-1",
    kind: "approval_request",
    status: "in_progress",
    requestId: "req-file-1",
    action: "file_change",
    title: "승인 화면 버튼 간격 조정",
    reason: "문서와 실제 화면 코드를 함께 수정합니다.",
    paths: [
      "docs/approval-guide.md",
      "app/apps/web/src/components/thread/cards/very_long_whitespace_free_approval_review_component_path_name.tsx",
    ],
    toolInput: {
      before: "gap-2",
      after: "gap-[var(--s3u)]",
    },
    options: ["allow_once", "allow_session", "deny"],
    ...overrides,
  };
}

describe("Approval Review Phase 1 (#1192 / #1299 R1-R6)", () => {
  beforeEach(() => {
    useConnectionStore.setState({ disconnected: false, viewOnly: false, hostInstanceId: "host-a" });
    useComposerStore.setState({ drafts: {} });
  });

  afterEach(() => {
    useConnectionStore.setState({ disconnected: false, viewOnly: false });
    cleanup();
    vi.restoreAllMocks();
  });

  it("R1 & R6: deduplicates identical requests, prioritizes open approvals, handles synthetic UI 1,000 identical-title requests (separate from server LIMIT 200), and guards ambiguous targets", () => {
    const notice = makeInboxApproval({
      id: "notice-1",
      kind: "message",
      requestId: null,
      title: "일반 안내",
    });
    const dupOlder = makeInboxApproval({
      id: "in-dup-1",
      sessionId: "sess-1",
      requestId: "req-same",
      updatedAt: "2026-12-14T20:00:01Z",
    });
    const dupNewer = makeInboxApproval({
      id: "in-dup-2",
      sessionId: "sess-1",
      requestId: "req-same",
      updatedAt: "2026-12-14T20:00:09Z",
    });
    const ordered = prioritizeActionableItems([notice, dupOlder, dupNewer]);
    expect(ordered).toHaveLength(2);
    expect(ordered[0]?.id).toBe("in-dup-2");
    expect(ordered[1]?.id).toBe("notice-1");

    const thousandSameTitle: InboxItem[] = Array.from({ length: 1000 }, (_, idx) =>
      makeInboxApproval({
        id: `in-bulk-${idx}`,
        sessionId: `sess-${idx % 10}`,
        requestId: `req-bulk-${idx}`,
        title: "동일 제목 파일 변경 승인 요청",
      }),
    );
    const dedupedBulk = dedupeApprovalInboxItems(thousandSameTitle);
    expect(dedupedBulk).toHaveLength(1000);
    expect(dedupedBulk[999]?.requestId).toBe("req-bulk-999");

    const sessions = [{ id: "sess-1", projectId: "proj-1" }];
    expect(
      resolveSafeApprovalTarget(makeInboxApproval({ sessionId: null, requestId: null }), sessions),
    ).toEqual({ kind: "fallback_list", reason: "ambiguous_identifier" });

    expect(
      resolveSafeApprovalTarget(
        makeInboxApproval({ sessionId: "sess-1", projectId: "proj-other" }),
        sessions,
      ),
    ).toEqual({ kind: "fallback_list", reason: "project_session_mismatch" });

    expect(shouldDeferSuggestionsForDraft("작성 중인 초안", 0)).toBe(true);
    expect(shouldDeferSuggestionsForDraft("   ", 1)).toBe(true);
    expect(shouldDeferSuggestionsForDraft("   ", 0)).toBe(false);
  });

  it("R2: shows verifiable file evidence without triggering execution on toggle, flags doc+UI scope mismatch, and blocks approval when evidence or revision is missing", () => {
    const client = createMockClient();
    const respondSpy = vi.spyOn(client, "respond").mockResolvedValue();

    renderWithClient(
      <ApprovalCard
        item={makeFileApprovalItem()}
        sessionId="sess-1"
        scopeRevision="2026-12-14T20:00:01Z"
        confirmedFileVersion="rev-1"
      />,
      client,
    );

    expect(screen.getByTestId("approval-scope-mismatch-notice")).toBeTruthy();
    const longPath =
      "app/apps/web/src/components/thread/cards/very_long_whitespace_free_approval_review_component_path_name.tsx";
    const toggleBtn = screen.getByTestId(`approval-file-toggle-${longPath}`);
    expect(toggleBtn.getAttribute("aria-expanded")).toBe("false");
    expect(screen.getByTestId(`approval-file-chevron-${longPath}`).className).toContain(
      "mr-[var(--s3u)]",
    );

    fireEvent.click(toggleBtn);
    expect(toggleBtn.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByTestId(`approval-file-body-${longPath}`).textContent).toContain("gap-2");
    expect(screen.getByTestId(`approval-file-body-${longPath}`).textContent).toContain(
      "gap-[var(--s3u)]",
    );
    expect(respondSpy).toHaveBeenCalledTimes(0);

    cleanup();

    renderWithClient(
      <ApprovalCard
        item={makeFileApprovalItem({ toolInput: undefined, command: undefined })}
        sessionId="sess-1"
        confirmedFileVersion="rev-10"
      />,
      client,
    );
    expect(screen.getByTestId("approval-blocked-reason")).toBeTruthy();
    expect((screen.getByTestId("approval-allow-once-btn") as HTMLButtonElement).disabled).toBe(
      true,
    );

    cleanup();

    renderWithClient(
      <ApprovalCard
        item={makeFileApprovalItem()}
        sessionId="sess-1"
        scopeRevision="2026-12-14T20:00:01Z"
        confirmedFileVersion={null}
      />,
      client,
    );
    expect(screen.getByTestId("approval-blocked-reason").textContent).toContain("최신 파일");
    expect((screen.getByTestId("approval-allow-once-btn") as HTMLButtonElement).disabled).toBe(
      true,
    );

    cleanup();

    const shaActionHash = "a".repeat(64);
    expect(isDistinctFileVersion(shaActionHash, shaActionHash)).toBe(false);
    expect(isDistinctFileVersion("2026-12-14T20:00:01Z", shaActionHash)).toBe(false);
    expect(isDistinctFileVersion("rev-42", shaActionHash)).toBe(true);
    renderWithClient(
      <ApprovalCard
        item={makeFileApprovalItem({
          toolInput: { before: "a", after: "b", actionHash: shaActionHash },
        })}
        sessionId="sess-1"
        confirmedFileVersion={shaActionHash}
      />,
      client,
    );
    expect(screen.getByTestId("approval-blocked-reason").textContent).toContain("actionHash");
    expect((screen.getByTestId("approval-allow-once-btn") as HTMLButtonElement).disabled).toBe(
      true,
    );

    cleanup();

    renderWithClient(
      <ApprovalReviewDetail
        inboxItem={makeInboxApproval({
          id: "in-ts-only",
          sessionId: "sess-1",
          requestId: "req-file-1",
          updatedAt: "2026-12-14T20:00:01Z",
        })}
        approvalItem={makeFileApprovalItem()}
        sessions={[{ id: "sess-1", projectId: "proj-1" }]}
      />,
      client,
    );
    expect(screen.getByTestId("approval-blocked-reason").textContent).toContain("최신 파일");
    expect((screen.getByTestId("approval-allow-once-btn") as HTMLButtonElement).disabled).toBe(
      true,
    );
  });

  it("R3 & R5: requires stacked 52px+ 0px-radius confirm dialog for allow_once and routes revision suggestion only to original composer draft", async () => {
    const client = createMockClient();
    const respondSpy = vi.spyOn(client, "respond").mockResolvedValue();
    const onDraftReady = vi.fn();

    renderWithClient(
      <ApprovalCard
        item={makeFileApprovalItem()}
        sessionId="sess-1"
        scopeRevision="rev-42"
        confirmedFileVersion="rev-42"
        onRevisionDraftReady={onDraftReady}
      />,
      client,
    );

    useComposerStore.getState().setText("sess-1", "    들여쓰기 유지  ");
    fireEvent.change(screen.getByTestId("approval-revision-input"), {
      target: { value: "문서만 먼저 수정해 주세요" },
    });
    fireEvent.click(screen.getByTestId("approval-revision-fill-btn"));
    expect(useComposerStore.getState().drafts["sess-1"]?.text).toBe(
      "    들여쓰기 유지  \n[수정 요청 · req-file-1] 문서만 먼저 수정해 주세요",
    );
    expect(screen.getByTestId("approval-revision-handoff-notice")).toBeTruthy();
    expect(onDraftReady).toHaveBeenCalledWith("sess-1");
    expect(respondSpy).toHaveBeenCalledTimes(0);

    fireEvent.click(screen.getByTestId("approval-allow-once-btn"));
    expect(respondSpy).toHaveBeenCalledTimes(0);

    const dialog = await screen.findByRole("dialog", { name: "이번 한 번 승인 확인" });
    expect(dialog.textContent).toContain("req-file-1");
    const confirmOnceBtn = within(dialog).getByRole("button", {
      name: "이번 한 번 승인",
    }) as HTMLButtonElement;
    const cancelBtn = within(dialog).getByRole("button", {
      name: "취소",
    }) as HTMLButtonElement;
    expect(confirmOnceBtn.disabled).toBe(false);
    expect(cancelBtn.disabled).toBe(false);

    fireEvent.click(confirmOnceBtn);
    fireEvent.click(confirmOnceBtn);

    await waitFor(() => {
      expect(respondSpy).toHaveBeenCalledTimes(1);
      expect(respondSpy).toHaveBeenCalledWith("sess-1", "req-file-1", {
        kind: "approval",
        decision: "allow_once",
      });
    });
  });

  it("R4: isolates revision drafts across request/version scopes and resyncs server state on error without blocking independent requests", async () => {
    const keyA = buildApprovalScopeKey({
      hostInstanceId: "host-a",
      accountId: "acc-1",
      projectId: "proj-1",
      sessionId: "sess-1",
      requestId: "req-a",
      revision: "rev-1",
    });
    const keyB = buildApprovalScopeKey({
      hostInstanceId: "host-a",
      accountId: "acc-1",
      projectId: "proj-1",
      sessionId: "sess-1",
      requestId: "req-b",
      revision: "rev-1",
    });
    expect(keyA).not.toBe(keyB);

    const baseClient = createMockClient();
    const snap = await baseClient.getSnapshot();
    const respondSpy = vi.fn(async (_sid: string, reqId: string) => {
      if (reqId === "req-a") {
        throw new Error("settled on another device (409)");
      }
    });
    const client = {
      ...baseClient,
      respond: respondSpy,
      getSnapshot: async (): Promise<Snapshot> => snap,
    };

    const { rerender, queryClient } = renderWithClient(
      <ApprovalCard
        item={makeFileApprovalItem({ requestId: "req-a" })}
        sessionId="sess-1"
        scopeRevision="rev-1"
        confirmedFileVersion="rev-1"
      />,
      client,
    );
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    fireEvent.change(screen.getByTestId("approval-revision-input"), {
      target: { value: "요청 A 전용 수정 초안" },
    });

    const wrap = (node: React.ReactNode) => (
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <TooltipProvider>{node}</TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>
    );

    rerender(
      wrap(
        <ApprovalReviewDetail
          inboxItem={makeInboxApproval({
            id: "in-b",
            sessionId: "sess-1",
            requestId: "req-b",
            updatedAt: "rev-1",
          })}
          approvalItem={makeFileApprovalItem({ requestId: "req-b" })}
          sessions={[{ id: "sess-1", projectId: "proj-1" }]}
        />,
      ),
    );
    expect((screen.getByTestId("approval-revision-input") as HTMLInputElement).value).toBe("");

    rerender(
      wrap(
        <ApprovalReviewDetail
          inboxItem={makeInboxApproval({
            id: "in-a",
            sessionId: "sess-1",
            requestId: "req-a",
            updatedAt: "rev-1",
          })}
          approvalItem={makeFileApprovalItem({ requestId: "req-a" })}
          confirmedFileVersion="rev-1"
          sessions={[{ id: "sess-1", projectId: "proj-1" }]}
        />,
      ),
    );
    expect((screen.getByTestId("approval-revision-input") as HTMLInputElement).value).toBe(
      "요청 A 전용 수정 초안",
    );

    fireEvent.click(screen.getByTestId("approval-allow-once-btn"));
    fireEvent.click(await screen.findByTestId("approval-confirm-once-btn"));

    await waitFor(() => {
      expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: snapshotKey });
      expect(screen.getByTestId("approval-lifecycle-phase").textContent).toContain("재조회");
    });

    const onFallback = vi.fn();
    rerender(
      wrap(
        <ApprovalReviewDetail
          inboxItem={makeInboxApproval({ sessionId: null, requestId: null })}
          sessions={[{ id: "sess-1", projectId: "proj-1" }]}
          onFallbackToList={onFallback}
        />,
      ),
    );
    fireEvent.click(screen.getByTestId("approval-review-fallback-btn"));
    expect(onFallback).toHaveBeenCalledWith("ambiguous_identifier");
  });

  it("maps live session_tool_approvals: opens Edit approval on the server action hash after showing the change, and keeps an Edit without content blocked", async () => {
    const hash64 = "a".repeat(64);
    const editRec: SessionToolApprovalRecord = SessionToolApprovalRecordSchema.parse({
      approvalId: "tapp-edit-1",
      sessionId: "sess-1",
      turnId: "turn-1",
      provider: "claude",
      requestId: "req-edit-1",
      toolKind: "edit",
      toolName: "Edit",
      toolInput: {
        file_path: "docs/approval-guide.md",
        old_string: "before",
        new_string: "after",
        diff: "@@ -1 +1 @@\n-before\n+after",
      },
      riskLevel: "medium",
      mobileApprovable: true,
      actionHash: hash64,
      status: "pending",
      decision: null,
      decisionReason: null,
      decidedBy: null,
      createdAt: "2026-12-14T10:00:00Z",
      expiresAt: "2026-12-14T10:02:00Z",
      decidedAt: null,
      consumedAt: null,
    });
    const bashRec: SessionToolApprovalRecord = SessionToolApprovalRecordSchema.parse({
      ...editRec,
      approvalId: "tapp-bash-1",
      requestId: "req-bash-1",
      toolKind: "execute",
      toolName: "Bash",
      toolInput: { command: "git status --short" },
      riskLevel: "high",
      mobileApprovable: false,
    });

    const editItem = toApprovalRequestItem(editRec);
    expect(editItem.action).toBe("file_change");
    expect(editItem.paths).toEqual(["docs/approval-guide.md"]);
    const editEv = extractApprovalEvidence(editItem, { actionHash: editRec.actionHash });
    expect(editEv.hasConfirmedFileVersion).toBe(false);
    expect(editEv.approvalBlockedReason).toBeNull();
    const pathOnlyEv = extractApprovalEvidence(
      toApprovalRequestItem({ ...editRec, toolInput: { file_path: "docs/approval-guide.md" } }),
      { actionHash: editRec.actionHash },
    );
    expect(pathOnlyEv.approvalBlockedReason).toContain("원문이 없어");

    const readLive = (
      toolName: string,
      toolInput: JsonValue,
      actionHash = hash64,
      targetCell?: ToolApprovalTargetCell,
      toolKind: ToolApprovalKind = "edit",
    ) => {
      const toolApproval: SessionToolApprovalRecord = {
        ...editRec,
        toolKind,
        toolName,
        toolInput,
        targetCell,
      };
      const live = extractApprovalEvidence(toApprovalRequestItem(toolApproval), {
        actionHash,
        toolApproval,
      });
      return {
        allowed: live.approvalBlockedReason === null,
        unused: live.hasUnusedArguments,
        shown: live.files.flatMap((file) =>
          file.changes.map((change) => [file.path, change.before, change.after, change.outcome]),
        ),
      };
    };
    const swap = { old_string: "old", new_string: "new" };
    expect(readLive("Edit", { file_path: "a.ts", old_string: "gone", new_string: "" })).toEqual({
      allowed: true,
      unused: false,
      shown: [["a.ts", "gone", null, "removed"]],
    });
    expect(
      readLive("Edit", { file_path: "a.ts", path: "decoy.ts", after: "decoy", ...swap }),
    ).toEqual({ allowed: true, unused: true, shown: [["a.ts", "old", "new", null]] });
    expect(readLive("Edit", { file_path: "a.ts", command: "decoy", diff: "decoy" })).toEqual({
      allowed: false,
      unused: true,
      shown: [],
    });
    expect(
      readLive("MultiEdit", {
        file_path: "a.ts",
        edits: [swap, { old_string: "gone", new_string: "" }],
      }),
    ).toEqual({
      allowed: true,
      unused: false,
      shown: [
        ["a.ts", "old", "new", null],
        ["a.ts", "gone", null, "removed"],
      ],
    });
    for (const edits of [[], [swap, "text"], [swap, { old_string: "old", new_string: 1 }]]) {
      expect(readLive("MultiEdit", { file_path: "a.ts", edits }).allowed).toBe(false);
    }
    expect(readLive("NotebookEdit", { notebook_path: "n.ipynb", new_source: "x = 1" })).toEqual({
      allowed: true,
      unused: false,
      shown: [["n.ipynb", null, "x = 1", null]],
    });
    expect(
      readLive("NotebookEdit", {
        notebook_path: "n.ipynb",
        cell_id: "c1",
        edit_mode: "delete",
        new_source: "decoy",
      }),
    ).toEqual({ allowed: false, unused: true, shown: [["n.ipynb", null, null, "removed"]] });
    const deleteCell = (targetCell: ToolApprovalTargetCell) =>
      readLive(
        "NotebookEdit",
        { notebook_path: "n.ipynb", cell_id: "c1", edit_mode: "delete", new_source: "" },
        hash64,
        targetCell,
      );
    for (const source of ["print(1)", ""]) {
      expect(deleteCell({ status: "read", cellType: "code", source })).toEqual({
        allowed: true,
        unused: false,
        shown: [["n.ipynb", source, null, "removed"]],
      });
    }
    expect(deleteCell({ status: "unavailable", reason: "cell_not_found" }).allowed).toBe(false);
    expect(readLive("Write", { file_path: "a.ts", content: "" })).toEqual({
      allowed: true,
      unused: false,
      shown: [["a.ts", null, null, "empty"]],
    });
    const readGiven = (toolInput: JsonValue, toolKind: ToolApprovalKind) => {
      const toolApproval = { ...editRec, toolName: "File a.ts", toolInput, toolKind };
      const { approvalBlockedReason, files, needsAllArguments } = extractApprovalEvidence(
        toApprovalRequestItem(toolApproval),
        { actionHash: hash64, toolApproval },
      );
      const change = files[0]?.changes[0];
      return {
        shown: [approvalBlockedReason === null, needsAllArguments, change?.given],
        reason: approvalBlockedReason,
        lacksDestination: change?.lacksDestination,
      };
    };
    const located = { Path: "a.ts", locations: [{ path: "a.ts" }] };
    expect(readGiven({ ...located, Content: "new", Overwrite: true }, "edit").shown).toEqual([
      true,
      true,
      [{ name: "Content", text: "new" }],
    ]);
    expect(readGiven({ ...located, Overwrite: true }, "edit").reason).toContain("쓸 내용이 없어");
    expect(readGiven(located, "delete").reason).toBeNull();
    for (const [destination, lacksDestination] of [
      [{}, true],
      [{ Destination: " " }, true],
      [{ Destination: "b.ts" }, false],
    ] as const) {
      expect(readGiven({ ...located, ...destination }, "move")).toMatchObject({
        reason: null,
        lacksDestination,
      });
    }
    expect(readLive("Edit", { file_path: "a.ts", ...swap }, `sha256:${hash64}`).allowed).toBe(
      false,
    );
    expect(
      extractApprovalEvidence({ ...editItem, requestId: " " }, { actionHash: hash64 })
        .approvalBlockedReason,
    ).not.toBeNull();

    const bashItem = toApprovalRequestItem(bashRec);
    expect(bashItem.action).toBe("command");
    expect(bashItem.command).toBe("git status --short");
    const bashEv = extractApprovalEvidence(bashItem, { actionHash: bashRec.actionHash });
    expect(bashEv.approvalBlockedReason).toBeNull();

    const unknownTool: SessionToolApprovalRecord = {
      ...editRec,
      approvalId: "tapp-mcp-1",
      requestId: "req-mcp-1",
      toolName: "mcp__fs__write_file",
      toolKind: "other",
      toolInput: { target: "a.ts", body: "x".repeat(300) },
      requestText: "지금 턴의 요청",
    };
    const expired: SessionToolApprovalRecord = {
      ...unknownTool,
      approvalId: "tapp-old-1",
      requestId: "req-old-1",
      status: "expired",
      decision: "deny",
      decisionReason: "expired",
    };
    const timedOut: SessionToolApprovalRecord = {
      ...expired,
      approvalId: "tapp-cli-1",
      requestId: "req-cli-1",
      decisionReason: "provider_timeout",
    };
    const unknownCards = renderWithClient(
      <>
        {[unknownTool, expired, timedOut].map((rec) => (
          <ApprovalCard
            key={rec.approvalId}
            item={toApprovalRequestItem(rec)}
            sessionId="sess-1"
            actionHash={rec.actionHash}
            toolApproval={rec}
          />
        ))}
      </>,
    );
    const settled = screen.getByTestId("approval-card-settled-req-old-1");
    expect(settled.textContent).toContain("Expired");
    expect(settled.textContent).not.toContain("Denied");
    expect(screen.getByTestId("approval-card-settled-req-cli-1").textContent).toContain(
      "cancelled it",
    );
    expect(screen.getByTestId("approval-original-request").textContent).toBe("지금 턴의 요청");
    fireEvent.click(screen.getByTestId("approval-allow-once-btn"));
    const review = await screen.findByTestId("approval-confirm-dialog");
    expect(review.querySelector("details")?.open).toBe(true);
    unknownCards.unmount();

    const onDecide = vi.fn().mockResolvedValue({ ok: true });
    renderWithClient(
      <>
        <ApprovalCard
          item={editItem}
          sessionId="sess-1"
          approvalId={editRec.approvalId}
          actionHash={editRec.actionHash}
          onDecide={onDecide}
        />
        <ApprovalCard
          item={bashItem}
          sessionId="sess-1"
          approvalId={bashRec.approvalId}
          actionHash={bashRec.actionHash}
          onDecide={onDecide}
        />
      </>,
    );

    const editCard = screen.getByTestId("approval-card-req-edit-1");
    expect(editCard.getAttribute("data-approval-id")).toBe("tapp-edit-1");
    const editApprove = editCard.querySelector(
      '[data-testid="approval-allow-once-btn"]',
    ) as HTMLButtonElement;
    expect(editApprove.disabled).toBe(false);
    fireEvent.click(editApprove);
    expect(onDecide).not.toHaveBeenCalled();
    const evidence = await screen.findByTestId("approval-confirm-file-evidence");
    expect(evidence.textContent).toContain("docs/approval-guide.md");
    expect(evidence.textContent).toContain("before");
    expect(evidence.textContent).toContain("after");
    const dialog = screen.getByTestId("approval-confirm-dialog");
    expect(dialog.querySelector('[data-testid="approval-args-unused-notice"]')).not.toBeNull();
    fireEvent.click(screen.getByTestId("approval-confirm-once-btn"));
    await waitFor(() => expect(onDecide).toHaveBeenCalledWith("allow_once"));
    onDecide.mockClear();

    const bashCard = screen.getByTestId("approval-card-req-bash-1");
    const bashApprove = bashCard.querySelector(
      '[data-testid="approval-allow-once-btn"]',
    ) as HTMLButtonElement;
    expect(bashApprove.disabled).toBe(false);
    fireEvent.click(bashApprove);
    await waitFor(() => expect(onDecide).toHaveBeenCalledWith("allow_once"));
  });

  it("invalidates live session tool approvals in finally even when decision POST fails with 409", async () => {
    const hash64 = "b".repeat(64);
    const pendingBash: SessionToolApprovalRecord = SessionToolApprovalRecordSchema.parse({
      approvalId: "tapp-409-1",
      sessionId: "sess-409",
      turnId: "turn-409",
      provider: "claude",
      requestId: "req-409-1",
      toolKind: "execute",
      toolName: "Bash",
      toolInput: { command: "git status --short" },
      riskLevel: "high",
      mobileApprovable: false,
      actionHash: hash64,
      status: "pending",
      decision: null,
      decisionReason: null,
      decidedBy: null,
      createdAt: "2026-12-14T10:00:00Z",
      expiresAt: "2026-12-14T10:02:00Z",
      decidedAt: null,
      consumedAt: null,
    });

    const isMockSpy = vi.spyOn(apiMod, "isMockMode", "get").mockReturnValue(false);
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (_input, init) => {
      if (init?.method === "POST") {
        return new Response(
          JSON.stringify({
            error: { code: "already_decided", message: "Already decided on another device" },
          }),
          { status: 409, headers: { "content-type": "application/json" } },
        );
      }
      return new Response(JSON.stringify({ approvals: [pendingBash] }), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });

    try {
      const { queryClient } = renderWithClient(<SessionToolApprovalsList sessionId="sess-409" />);
      const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
      const approveBtn = await screen.findByTestId("approval-allow-once-btn");
      fireEvent.click(approveBtn);

      await waitFor(() => {
        expect(invalidateSpy).toHaveBeenCalledWith({
          queryKey: sessionToolApprovalsKey("sess-409"),
        });
      });
    } finally {
      fetchSpy.mockRestore();
      isMockSpy.mockRestore();
    }
  });

  it("shows an approval that arrives while the list is still loading for the first time", async () => {
    const pending: SessionToolApprovalRecord = SessionToolApprovalRecordSchema.parse({
      approvalId: "tapp-race-1",
      sessionId: "sess-race",
      turnId: "turn-race",
      provider: "vendor-never-seen",
      requestId: "req-race-1",
      toolKind: "execute",
      toolName: "Bash",
      toolInput: { command: "git status --short" },
      riskLevel: "high",
      mobileApprovable: false,
      actionHash: "c".repeat(64),
      status: "pending",
      decision: null,
      decisionReason: null,
      decidedBy: null,
      createdAt: "2026-12-14T10:00:00Z",
      expiresAt: "2026-12-14T10:02:00Z",
      decidedAt: null,
      consumedAt: null,
    });
    const isMockSpy = vi.spyOn(apiMod, "isMockMode", "get").mockReturnValue(false);
    const firstList = Promise.withResolvers<Response>();
    let listReads = 0;
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      if (!String(input).includes("/sess-race/")) return Response.json({ approvals: [] });
      listReads += 1;
      return listReads === 1 ? firstList.promise : Response.json({ approvals: [pending] });
    });
    const { client, push, snapshot } = await liveClient();
    const { queryClient } = renderWithClient(
      <SessionToolApprovalsList sessionId="sess-race" />,
      client,
    );
    const stop = startRealtime(client, queryClient);
    try {
      await waitFor(() => expect(queryClient.getQueryData(snapshotKey)).toBeDefined());
      expect(listReads).toBe(1);
      push({
        type: "events",
        events: [
          {
            seq: snapshot.seq + 1,
            ts: "2026-12-14T10:00:00Z",
            type: "session.tool_approval.requested",
            sessionId: "sess-race",
            payload: pending,
          },
        ],
      } as unknown as UiServerMessage);
      firstList.resolve(Response.json({ approvals: [] }));
      expect(await screen.findByTestId("approval-allow-once-btn")).toBeTruthy();
    } finally {
      stop();
      fetchSpy.mockRestore();
      isMockSpy.mockRestore();
    }
  });

  it("blocks action and plan approvals in view-only mode, guards plan double-clicks, and preserves feedback on error", async () => {
    const client = createMockClient();
    const respondSpy = vi.spyOn(client, "respond").mockResolvedValue();

    renderWithClient(
      <ApprovalCard
        item={makeFileApprovalItem()}
        sessionId="sess-vo"
        confirmedFileVersion="rev-9"
      />,
      client,
    );
    act(() => useConnectionStore.setState({ viewOnly: true }));
    expect(screen.getByTestId("approval-blocked-reason").textContent).toMatch(
      /view only|보기 전용/,
    );
    const allowBtn = screen.getByTestId("approval-allow-once-btn") as HTMLButtonElement;
    const denyBtn = screen.getByTestId("approval-deny-btn") as HTMLButtonElement;
    expect(allowBtn.disabled).toBe(true);
    expect(denyBtn.disabled).toBe(true);
    fireEvent.click(allowBtn);
    fireEvent.click(denyBtn);
    expect(respondSpy).toHaveBeenCalledTimes(0);

    cleanup();

    const planItem: ItemOf<"approval_request"> = {
      id: "item-plan-1",
      kind: "approval_request",
      status: "in_progress",
      requestId: "req-plan-1",
      action: "plan",
      title: "Plan review",
      options: ["allow_once", "deny"],
    };
    const { queryClient } = renderWithClient(
      <ApprovalCard item={planItem} sessionId="sess-plan" />,
      client,
    );
    const approvePlan = screen.getByRole("button", { name: "계획 승인" }) as HTMLButtonElement;
    const keepPlan = screen.getByRole("button", { name: "계속 계획하기" }) as HTMLButtonElement;
    expect(approvePlan.disabled).toBe(true);
    expect(keepPlan.disabled).toBe(true);
    expect(screen.getByRole("alert").textContent).toMatch(/view only|보기 전용/);
    fireEvent.click(approvePlan);
    fireEvent.click(keepPlan);
    expect(respondSpy).toHaveBeenCalledTimes(0);

    act(() => useConnectionStore.setState({ viewOnly: false }));
    fireEvent.click(keepPlan);
    const feedback = screen.getByLabelText("계획에 대한 의견") as HTMLTextAreaElement;
    fireEvent.change(feedback, { target: { value: "keep draft feedback" } });

    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
    const gate = Promise.withResolvers<void>();
    respondSpy.mockImplementationOnce(async () => {
      await gate.promise;
      throw new Error("stale plan");
    });
    const submitKeep = screen.getByRole("button", { name: "계속 계획하기" });
    fireEvent.click(submitKeep);
    fireEvent.click(submitKeep);
    await waitFor(() => expect(respondSpy).toHaveBeenCalledTimes(1));
    await act(async () => gate.resolve());
    await waitFor(() => {
      expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: snapshotKey });
      expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["session", "sess-plan"] });
    });
    expect(feedback.value).toBe("keep draft feedback");
  });

  it.each([
    ["a file change", makeFileApprovalItem()],
    ["a plan", makeFileApprovalItem({ requestId: "req-plan-2", action: "plan", title: "Plan" })],
  ])("blocks %s while the browser is offline even if the caller says connected", (_name, item) => {
    const client = createMockClient();
    const respondSpy = vi.spyOn(client, "respond").mockResolvedValue();
    vi.spyOn(navigator, "onLine", "get").mockReturnValue(false);
    renderWithClient(
      <ApprovalCard
        item={item}
        sessionId="sess-off"
        confirmedFileVersion="rev-9"
        disconnected={false}
      />,
      client,
    );
    const buttons = screen.getAllByRole("button") as HTMLButtonElement[];
    const approve = buttons.filter((b) =>
      /approve|allow|deny|keep planning|계획 승인|계속 계획하기/i.test(b.textContent ?? ""),
    );
    expect(approve.length).toBeGreaterThan(1);
    for (const button of approve) {
      expect(button.disabled).toBe(true);
      fireEvent.click(button);
    }
    expect(respondSpy).not.toHaveBeenCalled();
    expect(document.body.textContent).toMatch(/You are offline|오프라인 상태/);
  });

  it("blocks a plan when only the caller knows the connection is lost", () => {
    renderWithClient(
      <ApprovalCard
        item={makeFileApprovalItem({ action: "plan", title: "Plan" })}
        sessionId="sess-off"
        disconnected
      />,
      createMockClient(),
    );
    expect((screen.getByRole("button", { name: "계획 승인" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
  });
});
