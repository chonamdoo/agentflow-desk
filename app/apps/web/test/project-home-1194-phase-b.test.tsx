import {
  AssistantMessageItem,
  type BotResultChecklistResponse,
  type Capabilities,
  type MaterialRef,
  type PatchBotResultChecklistItemRequest,
  type Project,
  type ProjectMaterialItem,
  type Session,
} from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  type BotRoomSummary,
  type BotRosterItem,
  BotWorkspace,
} from "@/components/bots/bot-workspace";
import type {
  BotGenUiBlockRow,
  BotResultChecklistResult,
  PostBotRoomMessagePayload,
} from "@/components/bots/bots-api";
import { SessionComposer } from "@/components/composer/composer";
import { roleDraftKey } from "@/components/orchestration/role-chat";
import { AssistantMessage } from "@/components/thread/messages";
import type { CodeDenClient } from "@/lib/api/client";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { agoLocalized } from "@/lib/format";
import {
  buildMaterialDraftPrompt,
  formatMaterialLabel,
  type MaterialDraftRef,
  toMaterialDraftRef,
} from "@/lib/project-materials";
import { sendToSession } from "@/lib/send-to-session";
import { dispatchBotMessageOrFallback } from "@/routes/bots";
import { HomePage } from "@/routes/home";
import { NewSessionPage } from "@/routes/new-session";
import { PmPage } from "@/routes/pm";
import { getDraft, newSessionDraftKey, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { getNewSessionDraft, useNewSessionStore } from "@/stores/new-session";
import { renderWithClient } from "./utils";

const SHA_V1 = "a".repeat(64);
const SHA_V2 = "b".repeat(64);
const SHA_NOTES = "c".repeat(64);
const PNG_B64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

function pasteImage(target: HTMLElement, name = "attachment.png") {
  const bytes = Uint8Array.from(atob(PNG_B64), (c) => c.charCodeAt(0));
  const file = new File([bytes], name, { type: "image/png" });
  fireEvent.paste(target, { clipboardData: { files: [file] } });
}

function makePhaseBCapabilities(opts: {
  materials?: boolean;
  materialRefGuard?: boolean;
  resultChecklists?: boolean;
}): Capabilities {
  return {
    schema: 1,
    items: {
      "projects.materials": opts.materials
        ? { state: "available" }
        : { state: "unavailable", reason: "disabled" },
      "sessions.material_ref_guard": opts.materialRefGuard
        ? { state: "available" }
        : { state: "unavailable", reason: "disabled" },
      "bots.result_checklists": opts.resultChecklists
        ? { state: "available" }
        : { state: "unavailable", reason: "disabled" },
    },
  };
}

function makeLocalProject(template: Project, id: string, name: string, path: string): Project {
  const { github: _github, ...rest } = template as Project & { github?: unknown };
  return {
    ...rest,
    id,
    name,
    slug: id.toLowerCase().replace(/[^a-z0-9-]/g, "-"),
    kind: "local",
    path,
    defaultBranch: "main",
    isGitRepo: false,
    killSwitch: false,
    archivedAt: null,
  };
}

const MATERIAL_DOC: ProjectMaterialItem = {
  materialId: "mat-event-plan",
  projectId: "p-notes",
  relPath: "docs/event-plan.md",
  title: "가을 행사 기획안",
  kind: "document",
  sizeBytes: 1280,
  mtime: "2026-12-14T05:30:00Z",
  sha256: SHA_V1,
  excerpt: "장소 예약과 연사 일정 초안입니다.",
  truncated: false,
};

const MATERIAL_NOTES: ProjectMaterialItem = {
  materialId: "mat-guest-notes",
  projectId: "p-notes",
  relPath: "notes/guests.txt",
  title: "초대 명단 메모",
  kind: "notes",
  sizeBytes: 640,
  mtime: "2026-12-14T04:00:00Z",
  sha256: SHA_NOTES,
  excerpt: "VIP 참석 여부 확인 대상 목록",
  truncated: false,
};

const SAMPLE_BOT: BotRosterItem = {
  botId: "bot-event",
  name: "행사 도우미",
  role: "event_assistant",
  originTemplateId: null,
  isPrimary: true,
  status: "idle",
  autonomyLevel: 1,
  writeMode: "read_only",
  soulSha256: "d".repeat(64),
  modelLabel: "default",
  harnessLabel: "tier-1",
  currentRunId: null,
  ephemeralSessions: [],
  computerState: "idle",
  memoryNotes: [],
  guards: [],
  capabilities: [],
  routines: [],
  deliverables: [],
  vaultCredentialRefs: [],
  usageSummary: { tokens24h: 0, costUsd24h: 0 },
};

const SAMPLE_ROOM: BotRoomSummary = {
  roomId: "room-event",
  name: "행사 준비방",
  activeChainStatus: "idle",
  state: "idle",
  memberCount: 1,
  members: ["bot-event"],
  turnSeq: 1,
};

const SAMPLE_CHECKLIST_GENUI_ROW: BotGenUiBlockRow = {
  blockId: "blk-event-checklist",
  messageId: "msg-1",
  activityType: "result_checklist",
  runId: null,
  status: "open",
  createdAt: 1700000000000,
  updatedAt: 1700000000000,
  content: {
    kind: "toggle_group",
    id: "blk-event-checklist",
    title: "행사 준비 체크리스트",
    items: [
      { id: "item-venue", label: "장소 계약 확인", enabled: false },
      { id: "item-catering", label: "다과 주문 확정", enabled: false },
    ],
  },
};

function makeBotClient(capabilities: Capabilities): CodeDenClient {
  const base = createMockClient();
  return {
    ...base,
    getSnapshot: async () => {
      const snap = await base.getSnapshot();
      return { ...snap, capabilities };
    },
  };
}

function SessionSendHarness({
  session,
  initialMaterialRef,
}: {
  readonly session: Session;
  readonly initialMaterialRef: MaterialRef;
}) {
  const [linked, setLinked] = useState<MaterialRef | null>(initialMaterialRef);
  const [errCode, setErrCode] = useState<string | null>(null);
  return (
    <div>
      <span data-testid="linked-state">{linked ? linked.id : "none"}</span>
      <span data-testid="err-state">{errCode ?? "ok"}</span>
      <SessionComposer
        session={session}
        running={false}
        materialRef={linked}
        onSendSuccess={() => setLinked(null)}
        onSendError={(err) => setErrCode(err instanceof ApiRequestError ? err.code : "unknown")}
      />
    </div>
  );
}

function BotMaterialHarness({
  initialMaterial,
  onRunBot,
  onSendRoomMessage,
}: {
  readonly initialMaterial: MaterialDraftRef;
  readonly onRunBot: (
    botId: string,
    prompt: string,
    projectId?: string,
    materialRef?: MaterialRef,
  ) => unknown;
  readonly onSendRoomMessage: (
    roomId: string,
    payload: PostBotRoomMessagePayload,
  ) => Promise<
    | { ok: true; room: null; message: null }
    | { ok: false; error: string; statusCode: number; code: string }
  >;
}) {
  const [botMat, setBotMat] = useState<MaterialDraftRef | null>(initialMaterial);
  const [roomMat, setRoomMat] = useState<MaterialDraftRef | null>(initialMaterial);
  const [roomId, setRoomId] = useState<string | null>(null);
  return (
    <div>
      <button type="button" data-testid="switch-to-room" onClick={() => setRoomId("room-event")}>
        room
      </button>
      <span data-testid="bot-mat-state">{botMat ? botMat.id : "none"}</span>
      <span data-testid="room-mat-state">{roomMat ? roomMat.id : "none"}</span>
      <BotWorkspace
        bots={[SAMPLE_BOT]}
        rooms={[SAMPLE_ROOM]}
        studios={[]}
        needsYouCards={[]}
        afProjects={[]}
        onDispatchTicket={() => {}}
        selectedBotId={roomId ? undefined : "bot-event"}
        selectedRoomId={roomId}
        botMaterialRef={botMat}
        onChangeBotMaterialRef={setBotMat}
        roomMaterialRef={roomMat}
        onChangeRoomMaterialRef={setRoomMat}
        onRunBot={onRunBot}
        onSendRoomMessage={onSendRoomMessage}
      />
    </div>
  );
}

beforeEach(() => {
  localStorage.clear();
  useComposerStore.setState({ drafts: {} });
  useNewSessionStore.setState({ drafts: {}, firstMessages: {} });
  useConnectionStore.setState({ auth: "ok", hostMode: "normal", disconnected: false });
  act(() => useLocaleStore.getState().setLanguage("ko"));
});

describe("Issue #1194 Phase B Web: B1 recent materials browse, preview, and draft protection", () => {
  it("hides materials panel and makes zero calls when projects.materials capability is unavailable", async () => {
    const base = createMockClient();
    const baseSnap = await base.getSnapshot();
    const template = baseSnap.projects[0];
    if (!template) throw new Error("expected mock project");
    const localProject = makeLocalProject(template, "p-notes", "행사 준비", "/work/event");
    const listMaterials = vi.fn();
    const client: CodeDenClient = {
      ...base,
      getSnapshot: async () => ({
        ...baseSnap,
        projects: [localProject],
        sessions: [],
        roleSessions: { orchestrator: null, pms: {} },
        capabilities: makePhaseBCapabilities({ materials: false }),
      }),
      projectMaterials: {
        list: listMaterials,
        preview: vi.fn(),
      },
    };

    renderWithClient(<PmPage projectId="p-notes" />, client);
    await screen.findByTestId("pm-d-guide");
    expect(screen.queryByTestId("pm-materials")).toBeNull();
    expect(listMaterials).not.toHaveBeenCalled();
  });

  it("browses and previews non-GitHub materials with zero writes and protects existing draft and attachments on switch", async () => {
    const base = createMockClient();
    const baseSnap = await base.getSnapshot();
    const template = baseSnap.projects[0];
    if (!template) throw new Error("expected mock project");
    const localProject = makeLocalProject(template, "p-notes", "행사 준비", "/work/event");
    const startSession = vi.fn(base.startSession);
    const sendRole = vi.fn(base.orchestration.send);
    const listMaterials = vi.fn().mockResolvedValue({
      projectId: "p-notes",
      items: [MATERIAL_DOC, MATERIAL_NOTES],
    });
    const previewMaterial = vi.fn().mockResolvedValue({
      ...MATERIAL_DOC,
      content: "# 가을 행사 기획안\n오후 2시 본행사 시작",
      previewAvailable: true,
    });
    const client: CodeDenClient = {
      ...base,
      startSession,
      orchestration: { ...base.orchestration, send: sendRole },
      getSnapshot: async () => ({
        ...baseSnap,
        projects: [localProject],
        sessions: [],
        roleSessions: { orchestrator: null, pms: {} },
        capabilities: makePhaseBCapabilities({ materials: true, materialRefGuard: true }),
      }),
      projectMaterials: {
        list: listMaterials,
        preview: previewMaterial,
      },
    };

    renderWithClient(<PmPage projectId="p-notes" />, client);
    await screen.findByTestId("pm-materials-card-mat-event-plan");
    const panel = screen.getByTestId("pm-materials");
    expect(listMaterials).toHaveBeenCalledWith("p-notes", { limit: 20 });

    const cards = panel.querySelectorAll("[data-material-id]");
    expect(cards).toHaveLength(2);
    expect(cards[0]?.getAttribute("data-material-id")).toBe("mat-event-plan");
    expect(cards[1]?.getAttribute("data-material-id")).toBe("mat-guest-notes");

    fireEvent.click(screen.getByTestId("pm-materials-preview-mat-event-plan"));
    const previewPane = await screen.findByTestId("pm-materials-preview-pane");
    expect(previewMaterial).toHaveBeenCalledWith("p-notes", "mat-event-plan", { forSend: false });
    expect(previewPane.textContent).toContain("오후 2시 본행사 시작");
    expect(startSession).not.toHaveBeenCalled();
    expect(sendRole).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("pm-materials-select-mat-event-plan"));
    const draftKey = roleDraftKey("pm", "p-notes");
    expect(getDraft(useComposerStore.getState(), draftKey).text).toContain("가을 행사 기획안");
    expect(screen.getByTestId("pm-material-draft-pill").getAttribute("data-material-id")).toBe(
      "mat-event-plan",
    );

    const textarea = screen.getByRole("textbox");
    pasteImage(textarea, "venue-map.png");
    await waitFor(() => {
      expect(getDraft(useComposerStore.getState(), draftKey).attachments).toHaveLength(1);
    });

    fireEvent.click(screen.getByTestId("pm-materials-select-mat-guest-notes"));
    const dialog = await screen.findByTestId("starter-overwrite-dialog");
    expect(dialog).toBeDefined();

    fireEvent.click(within(dialog).getByTestId("starter-overwrite-replace"));
    expect(getDraft(useComposerStore.getState(), draftKey).text).toContain("초대 명단 메모");
    expect(getDraft(useComposerStore.getState(), draftKey).attachments).toHaveLength(1);
    expect(screen.getByTestId("pm-material-draft-pill").getAttribute("data-material-id")).toBe(
      "mat-guest-notes",
    );

    fireEvent.click(screen.getByTestId("pm-materials-undo-replace"));
    expect(getDraft(useComposerStore.getState(), draftKey).text).toContain("가을 행사 기획안");
    expect(getDraft(useComposerStore.getState(), draftKey).attachments).toHaveLength(1);
    expect(screen.getByTestId("pm-material-draft-pill").getAttribute("data-material-id")).toBe(
      "mat-event-plan",
    );
    expect(startSession).not.toHaveBeenCalled();
    expect(sendRole).not.toHaveBeenCalled();
  });

  it("blocks PM initial send client-side with 0 POSTs when materialRef is linked, preserves draft and attachments, and sends normally after unlink", async () => {
    const base = createMockClient();
    const baseSnap = await base.getSnapshot();
    const template = baseSnap.projects[0];
    if (!template) throw new Error("expected mock project");
    const localProject = makeLocalProject(template, "p-notes", "행사 준비", "/work/event");
    const sendRole = vi.fn().mockResolvedValue(undefined);
    const previewMaterial = vi.fn();
    const client: CodeDenClient = {
      ...base,
      orchestration: { ...base.orchestration, send: sendRole },
      getSnapshot: async () => ({
        ...baseSnap,
        projects: [localProject],
        sessions: [],
        roleSessions: { orchestrator: null, pms: {} },
        capabilities: makePhaseBCapabilities({ materials: true, materialRefGuard: true }),
      }),
      projectMaterials: {
        list: vi.fn().mockResolvedValue({ projectId: "p-notes", items: [MATERIAL_DOC] }),
        preview: previewMaterial,
      },
    };

    renderWithClient(<PmPage projectId="p-notes" />, client);
    await screen.findByTestId("pm-materials-select-mat-event-plan");
    fireEvent.click(screen.getByTestId("pm-materials-select-mat-event-plan"));

    const draftKey = roleDraftKey("pm", "p-notes");
    const textarea = screen.getByRole("textbox");
    pasteImage(textarea, "plan.png");
    await waitFor(() => {
      expect(getDraft(useComposerStore.getState(), draftKey).attachments).toHaveLength(1);
    });
    const draftBeforeSend = getDraft(useComposerStore.getState(), draftKey).text;

    fireEvent.click(screen.getByRole("button", { name: "전송" }));
    const blocked = await screen.findByTestId("pm-material-send-blocked");
    expect(blocked.getAttribute("data-error-code")).toBe("route_unsupported");
    expect(screen.queryByTestId("pm-material-blocked-refresh")).toBeNull();
    expect(previewMaterial).not.toHaveBeenCalled();
    expect(sendRole).not.toHaveBeenCalled();
    expect(getDraft(useComposerStore.getState(), draftKey).text).toBe(draftBeforeSend);
    expect(getDraft(useComposerStore.getState(), draftKey).attachments).toHaveLength(1);

    fireEvent.click(screen.getByTestId("pm-material-blocked-unlink"));
    await waitFor(() => {
      expect(screen.queryByTestId("pm-material-send-blocked")).toBeNull();
      expect(screen.queryByTestId("pm-material-draft-pill")).toBeNull();
    });
    expect(getDraft(useComposerStore.getState(), draftKey).text).toBe(draftBeforeSend);
    expect(getDraft(useComposerStore.getState(), draftKey).attachments).toHaveLength(1);

    fireEvent.click(screen.getByRole("button", { name: "전송" }));
    await waitFor(() => {
      expect(sendRole).toHaveBeenCalledTimes(1);
    });
  });

  it("blocks existing PM session send with 0 POSTs when materialRef is linked and allows sendToSession only on agent/worker routes", async () => {
    const base = createMockClient();
    const baseSnap = await base.getSnapshot();
    const template = baseSnap.projects[0];
    const agentTemplate = baseSnap.sessions.find((s) => s.role === "agent");
    if (!template || !agentTemplate) throw new Error("expected mock project and agent session");
    const localProject = makeLocalProject(template, "p-notes", "행사 준비", "/work/event");
    const pmSession: Session = {
      ...agentTemplate,
      id: "s-pm-notes",
      role: "pm",
      projectId: "p-notes",
      status: "idle",
    };
    const sendRole = vi.fn().mockResolvedValue(undefined);
    const sendMessage = vi.fn().mockResolvedValue(undefined);
    const client: CodeDenClient = {
      ...base,
      sendMessage,
      orchestration: { ...base.orchestration, send: sendRole },
      getSnapshot: async () => ({
        ...baseSnap,
        projects: [localProject],
        sessions: [agentTemplate, pmSession],
        roleSessions: { orchestrator: null, pms: { "p-notes": pmSession.id } },
        capabilities: makePhaseBCapabilities({ materials: true, materialRefGuard: true }),
      }),
      getSessionDetail: async (id) => ({
        session: id === pmSession.id ? pmSession : agentTemplate,
        items: [],
        pendingApprovals: [],
        queuedMessages: 0,
        usage: null,
        followups: null,
        startMeta: null,
      }),
      projectMaterials: {
        list: vi.fn().mockResolvedValue({ projectId: "p-notes", items: [MATERIAL_DOC] }),
        preview: vi.fn(),
      },
    };

    const sampleMaterialRef: MaterialRef = {
      id: "mat-event-plan",
      projectId: "p-notes",
      sha256: SHA_V1,
      kind: "document",
    };

    await expect(
      sendToSession(client, pmSession, { text: "PM direct" }, "send", {
        materialRef: sampleMaterialRef,
      }),
    ).rejects.toMatchObject({ status: 501, code: "route_unsupported" });
    expect(sendRole).not.toHaveBeenCalled();
    expect(sendMessage).not.toHaveBeenCalled();

    await sendToSession(client, agentTemplate, { text: "Agent steer" }, "steer", {
      materialRef: sampleMaterialRef,
    });
    await sendToSession(client, agentTemplate, { text: "Agent queue" }, "queue", {
      materialRef: sampleMaterialRef,
    });
    expect(sendMessage).toHaveBeenNthCalledWith(
      1,
      agentTemplate.id,
      { text: "Agent steer" },
      "steer",
      { materialRef: sampleMaterialRef },
    );
    expect(sendMessage).toHaveBeenNthCalledWith(
      2,
      agentTemplate.id,
      { text: "Agent queue" },
      "queue",
      { materialRef: sampleMaterialRef },
    );

    renderWithClient(<PmPage projectId="p-notes" />, client, { withRouter: true });
    await screen.findByTestId("pm-materials-select-mat-event-plan");
    fireEvent.click(screen.getByTestId("pm-materials-select-mat-event-plan"));

    const textarea = await waitFor(() => {
      const el = document.querySelector("textarea");
      if (!el) throw new Error("expected PM session composer textarea");
      return el;
    });
    pasteImage(textarea, "existing-pm.png");
    await waitFor(() => {
      expect(getDraft(useComposerStore.getState(), pmSession.id).attachments).toHaveLength(1);
    });
    const draftBeforeSend = getDraft(useComposerStore.getState(), pmSession.id).text;

    fireEvent.keyDown(textarea, { key: "Enter" });
    const blocked = await screen.findByTestId("pm-material-send-blocked");
    expect(blocked.getAttribute("data-error-code")).toBe("route_unsupported");
    expect(sendRole).not.toHaveBeenCalled();
    expect(getDraft(useComposerStore.getState(), pmSession.id).text).toBe(draftBeforeSend);
    expect(getDraft(useComposerStore.getState(), pmSession.id).attachments).toHaveLength(1);

    fireEvent.click(screen.getByTestId("pm-material-blocked-unlink"));
    await waitFor(() => {
      expect(screen.queryByTestId("pm-material-send-blocked")).toBeNull();
    });
    fireEvent.keyDown(textarea, { key: "Enter" });
    await waitFor(() => {
      expect(sendRole).toHaveBeenCalledTimes(1);
    });
  });
});

describe("Issue #1194 Phase B Web: B3 send guard error handling and draft preservation", () => {
  it.each([
    { status: 403, code: "material_permission_denied" },
    { status: 410, code: "material_unavailable" },
    { status: 409, code: "material_version_mismatch" },
    { status: 409, code: "material_recipient_mismatch" },
    { status: 409, code: "material_request_mismatch" },
  ] as const)(
    "preserves draft, attachments, and materialRef on POST /api/sessions $status $code",
    async ({ status, code }) => {
      const base = createMockClient();
      const baseSnap = await base.getSnapshot();
      const template = baseSnap.projects[0];
      if (!template) throw new Error("expected mock project");
      const localProject = makeLocalProject(template, "p-notes", "행사 준비", "/work/event");
      const startSession = vi.fn().mockRejectedValue(new ApiRequestError(status, code, code));
      const client: CodeDenClient = {
        ...base,
        startSession,
        getSnapshot: async () => ({
          ...baseSnap,
          projects: [localProject],
          sessions: [],
          capabilities: makePhaseBCapabilities({ materials: true, materialRefGuard: true }),
        }),
        projectMaterials: {
          list: vi.fn().mockResolvedValue({ projectId: "p-notes", items: [MATERIAL_DOC] }),
          preview: vi.fn().mockResolvedValue({
            ...MATERIAL_DOC,
            sha256: SHA_V2,
            content: "Updated content",
            previewAvailable: true,
          }),
        },
      };

      const view = renderWithClient(<NewSessionPage projectId="p-notes" />, client, {
        withRouter: true,
      });
      await screen.findByTestId("new-session-materials-select-mat-event-plan");
      fireEvent.click(screen.getByTestId("new-session-materials-select-mat-event-plan"));

      const draftKey = newSessionDraftKey("p-notes");
      const textarea = view.container.querySelector("textarea");
      if (!textarea) throw new Error("expected composer textarea");
      pasteImage(textarea, "draft-img.png");
      await waitFor(() => {
        expect(getDraft(useComposerStore.getState(), draftKey).attachments).toHaveLength(1);
      });
      const expectedText = getDraft(useComposerStore.getState(), draftKey).text;

      fireEvent.keyDown(textarea, { key: "Enter" });
      const blocked = await screen.findByTestId("new-session-material-send-blocked");
      expect(blocked.getAttribute("data-error-code")).toBe(code);
      expect(startSession).toHaveBeenCalledTimes(1);
      expect(startSession.mock.calls[0]?.[0]?.materialRef).toEqual({
        id: "mat-event-plan",
        projectId: "p-notes",
        sha256: SHA_V1,
        kind: "document",
      });
      expect(getDraft(useComposerStore.getState(), draftKey).text).toBe(expectedText);
      expect(getDraft(useComposerStore.getState(), draftKey).attachments).toHaveLength(1);
      expect(getNewSessionDraft(useNewSessionStore.getState(), "p-notes").materialRef?.id).toBe(
        "mat-event-plan",
      );

      if (code === "material_version_mismatch") {
        fireEvent.click(screen.getByTestId("new-session-material-blocked-refresh"));
        await waitFor(() => {
          expect(screen.queryByTestId("new-session-material-send-blocked")).toBeNull();
        });
        expect(
          getNewSessionDraft(useNewSessionStore.getState(), "p-notes").materialRef?.sha256,
        ).toBe(SHA_V2);

        startSession.mockResolvedValueOnce({ status: "started", sessionId: "s-ok-1" });
        fireEvent.keyDown(textarea, { key: "Enter" });
        await waitFor(() => {
          expect(startSession).toHaveBeenCalledTimes(2);
        });
        expect(startSession.mock.calls[1]?.[0]?.materialRef?.sha256).toBe(SHA_V2);
        await waitFor(() => {
          expect(
            getNewSessionDraft(useNewSessionStore.getState(), "p-notes").materialRef,
          ).toBeUndefined();
        });
      }
    },
  );

  it("attaches materialRef on POST /api/orchestration/home/project-request, preserves draft on 409, and unlinks only on delivered", async () => {
    const base = createMockClient();
    const baseSnap = await base.getSnapshot();
    const template = baseSnap.projects[0];
    if (!template) throw new Error("expected mock project");
    const localProject = makeLocalProject(template, "p-notes", "행사 준비", "/work/event");
    const sendHomeProjectRequest = vi
      .fn()
      .mockRejectedValueOnce(
        new ApiRequestError(409, "material_request_mismatch", "non-code material with code task"),
      )
      .mockResolvedValueOnce({
        kind: "delivered",
        bindingId: "bind-1",
        homeMessageId: "hm-1",
        projectId: "p-notes",
        sessionId: "s-pm-1",
      });
    const client: CodeDenClient = {
      ...base,
      orchestration: { ...base.orchestration, sendHomeProjectRequest },
      getSnapshot: async () => ({
        ...baseSnap,
        projects: [localProject],
        sessions: [],
        roleSessions: { orchestrator: null, pms: {} },
        capabilities: makePhaseBCapabilities({ materials: true, materialRefGuard: true }),
      }),
      projectMaterials: {
        list: vi.fn().mockResolvedValue({ projectId: "p-notes", items: [MATERIAL_DOC] }),
        preview: vi.fn(),
      },
    };

    renderWithClient(<HomePage />, client, { withRouter: true });
    await screen.findByTestId("home-starter-writing");
    expect(screen.queryByTestId("home-project-target-picker")).toBeNull();

    const box = screen.getByLabelText("메시지") as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "/pm" } });
    const targetSelect = await screen.findByTestId("home-project-target-select");
    fireEvent.change(targetSelect, { target: { value: "p-notes" } });
    expect(box.value).toBe("");

    await screen.findByTestId("home-materials-select-mat-event-plan");
    fireEvent.click(screen.getByTestId("home-materials-select-mat-event-plan"));

    const draftKey = roleDraftKey("orchestrator", null);
    const draftBeforeSend = getDraft(useComposerStore.getState(), draftKey).text;
    fireEvent.click(screen.getByRole("button", { name: "전송" }));

    const blocked = await screen.findByTestId("home-material-send-blocked");
    expect(blocked.getAttribute("data-error-code")).toBe("material_request_mismatch");
    expect(sendHomeProjectRequest).toHaveBeenCalledTimes(1);
    expect(sendHomeProjectRequest.mock.calls[0]?.[0]?.materialRef).toEqual({
      id: "mat-event-plan",
      projectId: "p-notes",
      sha256: SHA_V1,
      kind: "document",
    });
    expect(getDraft(useComposerStore.getState(), draftKey).text).toBe(draftBeforeSend);

    fireEvent.click(screen.getByRole("button", { name: "전송" }));
    await waitFor(() => {
      expect(sendHomeProjectRequest).toHaveBeenCalledTimes(2);
    });
    await waitFor(() => {
      expect(screen.queryByTestId("home-material-draft-pill")).toBeNull();
    });
  });

  it("attaches materialRef on POST /api/sessions/:id/messages and preserves draft and attachments until send succeeds", async () => {
    const base = createMockClient();
    const baseSnap = await base.getSnapshot();
    const session: Session | undefined = baseSnap.sessions.find((s) => s.role === "agent");
    if (!session) throw new Error("expected agent session");
    const sendMessage = vi
      .fn()
      .mockRejectedValueOnce(new ApiRequestError(409, "material_version_mismatch", "stale"))
      .mockResolvedValueOnce(undefined);
    const client: CodeDenClient = {
      ...base,
      sendMessage,
      getSnapshot: async () => ({
        ...baseSnap,
        capabilities: makePhaseBCapabilities({ materials: true, materialRefGuard: true }),
      }),
    };

    const materialRef: MaterialRef = {
      id: "mat-event-plan",
      projectId: session.projectId ?? "p-notes",
      sha256: SHA_V1,
      kind: "document",
    };

    const view = renderWithClient(
      <SessionSendHarness session={session} initialMaterialRef={materialRef} />,
      client,
      { withRouter: true },
    );
    await waitFor(() => {
      expect(view.container.querySelector("textarea")).not.toBeNull();
    });
    const textarea = view.container.querySelector("textarea");
    if (!textarea) throw new Error("expected session composer textarea");
    fireEvent.change(textarea, { target: { value: "이 자료 기준으로 정리해 주세요" } });
    pasteImage(textarea, "note.png");
    await waitFor(() => {
      expect(getDraft(useComposerStore.getState(), session.id).attachments).toHaveLength(1);
    });

    fireEvent.keyDown(textarea, { key: "Enter" });
    await waitFor(() => {
      expect(screen.getByTestId("err-state").textContent).toBe("material_version_mismatch");
    });
    expect(sendMessage).toHaveBeenCalledWith(
      session.id,
      expect.objectContaining({ text: "이 자료 기준으로 정리해 주세요" }),
      "send",
      { materialRef },
    );
    expect(getDraft(useComposerStore.getState(), session.id).text).toBe(
      "이 자료 기준으로 정리해 주세요",
    );
    expect(getDraft(useComposerStore.getState(), session.id).attachments).toHaveLength(1);
    expect(screen.getByTestId("linked-state").textContent).toBe("mat-event-plan");

    fireEvent.keyDown(textarea, { key: "Enter" });
    await waitFor(() => {
      expect(screen.getByTestId("linked-state").textContent).toBe("none");
    });
    expect(getDraft(useComposerStore.getState(), session.id).text).toBe("");
    expect(getDraft(useComposerStore.getState(), session.id).attachments).toHaveLength(0);
  });

  it("attaches materialRef on 1:1 bot and room messages, preserves draft on 409, and unlinks only on success", async () => {
    const client = makeBotClient(
      makePhaseBCapabilities({ materials: true, materialRefGuard: true, resultChecklists: true }),
    );
    const botMaterial: MaterialDraftRef = toMaterialDraftRef(MATERIAL_DOC);
    const onRunBot = vi
      .fn()
      .mockResolvedValueOnce({
        ok: false,
        error: "project mismatch",
        statusCode: 409,
        code: "material_recipient_mismatch",
      })
      .mockResolvedValueOnce(true);
    const onSendRoomMessage = vi
      .fn<
        (
          roomId: string,
          payload: PostBotRoomMessagePayload,
        ) => Promise<
          | { ok: true; room: null; message: null }
          | { ok: false; error: string; statusCode: number; code: string }
        >
      >()
      .mockResolvedValueOnce({
        ok: false,
        error: "stale version",
        statusCode: 409,
        code: "material_version_mismatch",
      })
      .mockResolvedValueOnce({ ok: true, room: null, message: null });

    renderWithClient(
      <BotMaterialHarness
        initialMaterial={botMaterial}
        onRunBot={onRunBot}
        onSendRoomMessage={onSendRoomMessage}
      />,
      client,
    );
    const botInput = await screen.findByTestId("bot-run-prompt-input");
    fireEvent.change(botInput, { target: { value: "행사 안내문 초안 써 주세요" } });
    fireEvent.submit(screen.getByTestId("bot-run-form"));

    const blockedBot = await screen.findByTestId("bot-material-send-blocked");
    expect(blockedBot.getAttribute("data-error-code")).toBe("material_recipient_mismatch");
    expect(onRunBot).toHaveBeenCalledWith("bot-event", "행사 안내문 초안 써 주세요", undefined, {
      id: "mat-event-plan",
      projectId: "p-notes",
      sha256: SHA_V1,
      kind: "document",
    });
    expect((botInput as HTMLTextAreaElement).value).toBe("행사 안내문 초안 써 주세요");
    expect(screen.getByTestId("bot-mat-state").textContent).toBe("mat-event-plan");

    fireEvent.submit(screen.getByTestId("bot-run-form"));
    await waitFor(() => {
      expect(screen.getByTestId("bot-mat-state").textContent).toBe("none");
    });

    fireEvent.click(screen.getByTestId("switch-to-room"));
    const roomInput = await screen.findByTestId("room-composer-input");
    fireEvent.change(roomInput, { target: { value: "모두 같이 일정 검토해 주세요" } });
    fireEvent.submit(roomInput.closest("form") as HTMLFormElement);

    const blockedRoom = await screen.findByTestId("room-material-send-blocked");
    expect(blockedRoom.getAttribute("data-error-code")).toBe("material_version_mismatch");
    expect(onSendRoomMessage).toHaveBeenCalledWith(
      "room-event",
      expect.objectContaining({
        content: "모두 같이 일정 검토해 주세요",
        materialRef: {
          id: "mat-event-plan",
          projectId: "p-notes",
          sha256: SHA_V1,
          kind: "document",
        },
      }),
    );
    expect((roomInput as HTMLTextAreaElement).value).toBe("모두 같이 일정 검토해 주세요");
    expect(screen.getByTestId("room-mat-state").textContent).toBe("mat-event-plan");

    fireEvent.submit(roomInput.closest("form") as HTMLFormElement);
    await waitFor(() => {
      expect(screen.getByTestId("room-mat-state").textContent).toBe("none");
    });
  });

  it("prevents stale Home refreshMaterial from overwriting newer unlink/selection and never reuses requestId after materialRef change or unlink", async () => {
    const base = createMockClient();
    const baseSnap = await base.getSnapshot();
    const template = baseSnap.projects[0];
    if (!template) throw new Error("expected mock project");
    const localProject = makeLocalProject(template, "p-notes", "행사 준비", "/work/event");

    let resolveSlowRefresh: ((value: unknown) => void) | null = null;
    const previewMaterial = vi
      .fn()
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            resolveSlowRefresh = resolve;
          }),
      )
      .mockResolvedValueOnce({
        ...MATERIAL_DOC,
        sha256: SHA_V2,
        content: "Updated content",
        previewAvailable: true,
      });

    const sendHomeProjectRequest = vi
      .fn()
      .mockRejectedValueOnce(new ApiRequestError(409, "material_version_mismatch", "stale"))
      .mockRejectedValueOnce(new ApiRequestError(503, "temporarily_unavailable", "retry later"))
      .mockResolvedValueOnce({
        kind: "delivered",
        bindingId: "bind-fresh-1",
        homeMessageId: "hm-fresh-1",
        projectId: "p-notes",
        sessionId: "s-pm-1",
      });

    const client: CodeDenClient = {
      ...base,
      orchestration: { ...base.orchestration, sendHomeProjectRequest },
      getSnapshot: async () => ({
        ...baseSnap,
        projects: [localProject],
        sessions: [],
        roleSessions: { orchestrator: null, pms: {} },
        capabilities: makePhaseBCapabilities({ materials: true, materialRefGuard: true }),
      }),
      projectMaterials: {
        list: vi.fn().mockResolvedValue({
          projectId: "p-notes",
          items: [MATERIAL_DOC, MATERIAL_NOTES],
        }),
        preview: previewMaterial,
      },
    };

    renderWithClient(<HomePage />, client, { withRouter: true });
    await screen.findByTestId("home-starter-writing");
    expect(screen.queryByTestId("home-project-target-picker")).toBeNull();

    const box = screen.getByLabelText("메시지") as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "/pm" } });
    const targetSelect = await screen.findByTestId("home-project-target-select");
    fireEvent.change(targetSelect, { target: { value: "p-notes" } });
    expect(box.value).toBe("");
    await screen.findByTestId("home-materials-select-mat-event-plan");
    fireEvent.click(screen.getByTestId("home-materials-select-mat-event-plan"));

    fireEvent.click(screen.getByRole("button", { name: "전송" }));
    await screen.findByTestId("home-material-send-blocked");

    fireEvent.click(screen.getByTestId("home-material-blocked-refresh"));
    await waitFor(() => {
      expect(previewMaterial).toHaveBeenCalledTimes(1);
    });

    fireEvent.click(screen.getByTestId("home-material-blocked-unlink"));
    await waitFor(() => {
      expect(screen.queryByTestId("home-material-draft-pill")).toBeNull();
    });

    await act(async () => {
      resolveSlowRefresh?.({
        ...MATERIAL_DOC,
        sha256: SHA_V2,
        content: "Late response",
        previewAvailable: true,
      });
    });
    expect(screen.queryByTestId("home-material-draft-pill")).toBeNull();

    fireEvent.click(screen.getByTestId("home-materials-select-mat-event-plan"));
    const replaceDialog = await screen.findByTestId("starter-overwrite-dialog");
    fireEvent.click(within(replaceDialog).getByTestId("starter-overwrite-replace"));
    expect(screen.getByTestId("home-material-draft-pill").getAttribute("data-material-id")).toBe(
      "mat-event-plan",
    );

    fireEvent.click(screen.getByRole("button", { name: "전송" }));
    await waitFor(() => {
      expect(sendHomeProjectRequest).toHaveBeenCalledTimes(2);
    });
    const transientReq = sendHomeProjectRequest.mock.calls[1]?.[0];
    expect(transientReq?.requestId).toBeTruthy();
    expect(transientReq?.homeMessageId).toBeTruthy();
    expect(transientReq?.materialRef?.sha256).toBe(SHA_V1);

    fireEvent.click(screen.getByTestId("home-material-draft-unlink"));
    await waitFor(() => {
      expect(screen.queryByTestId("home-material-draft-pill")).toBeNull();
    });

    fireEvent.click(screen.getByRole("button", { name: "전송" }));
    await waitFor(() => {
      expect(sendHomeProjectRequest).toHaveBeenCalledTimes(3);
    });
    const afterUnlinkReq = sendHomeProjectRequest.mock.calls[2]?.[0];
    expect(afterUnlinkReq?.materialRef).toBeUndefined();
    expect(afterUnlinkReq?.requestId).not.toBe(transientReq?.requestId);
    expect(afterUnlinkReq?.homeMessageId).not.toBe(transientReq?.homeMessageId);
  });

  it("blocks Home /confirm and untargeted orchestrator routes with 0 POSTs when materialRef is linked, and allows normal confirm after unlink", async () => {
    const base = createMockClient();
    const baseSnap = await base.getSnapshot();
    const template = baseSnap.projects[0];
    if (!template) throw new Error("expected mock project");
    const projectA = makeLocalProject(template, "p-notes", "행사 준비", "/work/event");
    const projectB = makeLocalProject(template, "p-notes-2", "행사 준비 2", "/work/event-2");

    const sendRole = vi.fn().mockResolvedValue(undefined);
    const sendHomeProjectRequest = vi.fn().mockResolvedValueOnce({
      kind: "ambiguous_project_target",
      bindingId: "bind-ambig-1",
      homeMessageId: "hm-ambig-1",
      reason: "multiple_matches",
      candidates: [
        { projectId: projectA.id, projectName: projectA.name, targetEpoch: projectA.createdAt },
        { projectId: projectB.id, projectName: projectB.name, targetEpoch: projectB.createdAt },
      ],
      wakes: 0,
    });
    const confirmHomeProjectRequest = vi.fn().mockResolvedValueOnce({
      kind: "delivered",
      bindingId: "bind-ambig-1",
      homeMessageId: "hm-ambig-1",
      projectId: projectA.id,
      sessionId: "s-pm-a",
    });

    const client: CodeDenClient = {
      ...base,
      orchestration: {
        ...base.orchestration,
        send: sendRole,
        sendHomeProjectRequest,
        confirmHomeProjectRequest,
      },
      getSnapshot: async () => ({
        ...baseSnap,
        projects: [projectA, projectB],
        sessions: [],
        roleSessions: { orchestrator: null, pms: {} },
        capabilities: makePhaseBCapabilities({ materials: true, materialRefGuard: true }),
      }),
      projectMaterials: {
        list: vi.fn().mockResolvedValue({ projectId: projectA.id, items: [MATERIAL_DOC] }),
        preview: vi.fn(),
      },
    };

    renderWithClient(<HomePage />, client, { withRouter: true });
    await screen.findByTestId("home-starter-writing");
    expect(screen.queryByTestId("home-project-target-picker")).toBeNull();

    const box = screen.getByLabelText("메시지") as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "/pm" } });
    const targetSelect = await screen.findByTestId("home-project-target-select");
    fireEvent.change(targetSelect, { target: { value: projectA.id } });
    expect(box.value).toBe("");
    await screen.findByTestId("home-materials-select-mat-event-plan");
    fireEvent.click(screen.getByTestId("home-materials-select-mat-event-plan"));

    fireEvent.change(targetSelect, { target: { value: "" } });
    expect(screen.getByTestId("home-project-target-picker").getAttribute("data-selected")).toBe(
      "false",
    );
    fireEvent.click(screen.getByRole("button", { name: "전송" }));
    const untargetedBlocked = await screen.findByTestId("home-material-send-blocked");
    expect(untargetedBlocked.getAttribute("data-error-code")).toBe("route_unsupported");
    expect(sendRole).not.toHaveBeenCalled();

    fireEvent.change(targetSelect, { target: { value: projectA.id } });
    expect(box.value).toContain("가을 행사 기획안");
    fireEvent.click(screen.getByRole("button", { name: "전송" }));
    const confirmBtn = await screen.findByTestId(`home-project-candidate-${projectA.id}`);
    fireEvent.click(confirmBtn);
    const confirmBlocked = await screen.findByTestId("home-material-send-blocked");
    expect(confirmBlocked.getAttribute("data-error-code")).toBe("route_unsupported");
    expect(confirmHomeProjectRequest).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("home-material-blocked-unlink"));
    await waitFor(() => {
      expect(screen.queryByTestId("home-material-send-blocked")).toBeNull();
    });
    fireEvent.click(screen.getByTestId(`home-project-candidate-${projectA.id}`));
    await waitFor(() => {
      expect(confirmHomeProjectRequest).toHaveBeenCalledTimes(1);
    });
    expect(confirmHomeProjectRequest.mock.calls[0]?.[1]).not.toHaveProperty("materialRef");

    fireEvent.click(screen.getByTestId("home-project-target-clear"));
    expect(screen.queryByTestId("home-project-target-picker")).toBeNull();
  });

  it("issues a fresh clientMessageId on room send after unlinking materialRef following a retryable failure", async () => {
    const client = makeBotClient(
      makePhaseBCapabilities({ materials: true, materialRefGuard: true, resultChecklists: true }),
    );
    const botMaterial: MaterialDraftRef = toMaterialDraftRef(MATERIAL_DOC);
    const onSendRoomMessage = vi
      .fn<
        (
          roomId: string,
          payload: PostBotRoomMessagePayload,
        ) => Promise<
          | { ok: true; room: null; message: null }
          | { ok: false; error: string; statusCode: number; code: string }
        >
      >()
      .mockResolvedValueOnce({
        ok: false,
        error: "temporary error",
        statusCode: 503,
        code: "service_unavailable",
      })
      .mockResolvedValueOnce({ ok: true, room: null, message: null });

    renderWithClient(
      <BotMaterialHarness
        initialMaterial={botMaterial}
        onRunBot={vi.fn()}
        onSendRoomMessage={onSendRoomMessage}
      />,
      client,
    );

    fireEvent.click(screen.getByTestId("switch-to-room"));
    const roomInput = await screen.findByTestId("room-composer-input");
    fireEvent.change(roomInput, { target: { value: "룸 자료 재시도 검증" } });
    fireEvent.submit(roomInput.closest("form") as HTMLFormElement);

    await waitFor(() => {
      expect(onSendRoomMessage).toHaveBeenCalledTimes(1);
    });
    const firstPayload = onSendRoomMessage.mock.calls[0]?.[1];
    expect(firstPayload?.materialRef?.id).toBe("mat-event-plan");

    fireEvent.click(screen.getByTestId("room-material-draft-unlink"));
    await waitFor(() => {
      expect(screen.getByTestId("room-mat-state").textContent).toBe("none");
    });

    fireEvent.submit(roomInput.closest("form") as HTMLFormElement);
    await waitFor(() => {
      expect(onSendRoomMessage).toHaveBeenCalledTimes(2);
    });
    const secondPayload = onSendRoomMessage.mock.calls[1]?.[1];
    expect(secondPayload?.materialRef).toBeUndefined();
    expect(secondPayload?.clientMessageId).not.toBe(firstPayload?.clientMessageId);
  });

  it("blocks POST /api/bots/:id/runs fallback when materialRef is attached, preserving draft and showing route_unsupported", async () => {
    const fetchCalls: { url: string; method: string }[] = [];
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      const method = init?.method ?? "GET";
      fetchCalls.push({ url, method });
      if (url.includes("/api/bots/bot-event/messages")) {
        return new Response(
          JSON.stringify({ error: { code: "not_found", message: "messages route unavailable" } }),
          { status: 404, headers: { "content-type": "application/json" } },
        );
      }
      if (url.includes("/api/bots/bot-event/runs")) {
        return new Response(
          JSON.stringify({
            run: {
              runId: "run-fallback-1",
              botId: "bot-event",
              status: "running",
              prompt: "plain",
              startedAt: 1700000000000,
              updatedAt: 1700000000000,
            },
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      return new Response(JSON.stringify({}), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });

    try {
      const client = makeBotClient(
        makePhaseBCapabilities({ materials: true, materialRefGuard: true, resultChecklists: true }),
      );
      const botMaterial: MaterialDraftRef = toMaterialDraftRef(MATERIAL_DOC);
      renderWithClient(
        <BotMaterialHarness
          initialMaterial={botMaterial}
          onRunBot={async (botId, prompt, projectId, materialRef) => {
            const out = await dispatchBotMessageOrFallback(botId, prompt, {
              clientMessageId: "cm-guard-1",
              projectId,
              materialRef,
            });
            if (out.kind === "error") {
              return { ok: false, error: out.error, code: out.code, statusCode: out.statusCode };
            }
            return true;
          }}
          onSendRoomMessage={vi.fn()}
        />,
        client,
      );

      const botInput = await screen.findByTestId("bot-run-prompt-input");
      fireEvent.change(botInput, { target: { value: "자료 포함 봇 요청" } });
      fireEvent.submit(screen.getByTestId("bot-run-form"));

      const blocked = await screen.findByTestId("bot-material-send-blocked");
      expect(blocked.getAttribute("data-error-code")).toBe("route_unsupported");
      expect(fetchCalls.filter((c) => c.url.includes("/api/bots/bot-event/runs"))).toHaveLength(0);
      expect((botInput as HTMLTextAreaElement).value).toBe("자료 포함 봇 요청");
      expect(screen.getByTestId("bot-mat-state").textContent).toBe("mat-event-plan");

      const plainFallback = await dispatchBotMessageOrFallback("bot-event", "plain", {
        clientMessageId: "cm-plain-1",
      });
      expect(plainFallback.kind).toBe("run");
      expect(fetchCalls.filter((c) => c.url.includes("/api/bots/bot-event/runs"))).toHaveLength(1);
    } finally {
      fetchSpy.mockRestore();
    }
  });

  it.each([404, 405] as const)(
    "forwards explicit modelSelection to POST /api/bots/:id/messages and blocks /runs fallback on %i",
    async (status) => {
      const modelSelection = { provider: "claude", model: "claude-test", accountId: "host:claude" };
      const code = status === 404 ? "not_found" : "method_not_allowed";
      const fetchSpy = vi
        .spyOn(globalThis, "fetch")
        .mockImplementation(async () =>
          Response.json({ error: { code, message: "messages route unavailable" } }, { status }),
        );
      try {
        const out = await dispatchBotMessageOrFallback("bot-event", "모델 선택 봇 요청", {
          clientMessageId: `cm-model-${status}`,
          modelSelection,
        });
        expect(out).toMatchObject({
          kind: "error",
          code: "route_unsupported",
          statusCode: status,
          fromChat: true,
        });
        expect(fetchSpy).toHaveBeenCalledTimes(1);
        const [input, init] = fetchSpy.mock.calls[0] ?? [];
        const url = input instanceof Request ? input.url : String(input ?? "");
        expect(new URL(url, "http://localhost").pathname).toBe("/api/bots/bot-event/messages");
        expect(init?.method).toBe("POST");
        expect(JSON.parse(typeof init?.body === "string" ? init.body : "{}")).toMatchObject({
          content: "모델 선택 봇 요청",
          clientMessageId: `cm-model-${status}`,
          modelSelection,
        });
      } finally {
        fetchSpy.mockRestore();
      }
    },
  );

  it("wires HomePage useHomeProjectRequestController with existing orchestrator session draftKey", async () => {
    const base = createMockClient();
    const baseSnap = await base.getSnapshot();
    const template = baseSnap.projects[0];
    const agentTemplate = baseSnap.sessions.find((s) => s.role === "agent");
    if (!template || !agentTemplate) throw new Error("expected mock project and session");
    const localProject = makeLocalProject(template, "p-notes", "행사 준비", "/work/event");
    const orchSession: Session = {
      ...agentTemplate,
      id: "s-orch-existing",
      role: "orchestrator",
      projectId: null,
      rootThreadId: "t-orch-existing",
      status: "idle",
      archivedAt: null,
    };
    const sendHomeProjectRequest = vi.fn().mockResolvedValueOnce({
      kind: "delivered",
      bindingId: "bind-orch-1",
      homeMessageId: "hm-orch-1",
      projectId: "p-notes",
      sessionId: "s-pm-notes",
    });
    const client: CodeDenClient = {
      ...base,
      orchestration: { ...base.orchestration, sendHomeProjectRequest },
      getSnapshot: async () => ({
        ...baseSnap,
        projects: [localProject],
        sessions: [orchSession],
        roleSessions: { orchestrator: orchSession.id, pms: {} },
        capabilities: makePhaseBCapabilities({ materials: true, materialRefGuard: true }),
      }),
      getSessionSnapshot: async () => ({
        seq: 1,
        session: orchSession,
        threads: [
          {
            id: "t-orch-existing",
            sessionId: orchSession.id,
            parentThreadId: null,
            parentItemId: null,
            title: null,
            agentType: null,
            createdAt: orchSession.createdAt,
          },
        ],
        turns: [],
        items: [],
        earlierTurns: 0,
      }),
      getSessionDetail: async () => ({
        session: orchSession,
        items: [],
        pendingApprovals: [],
        queuedMessages: 0,
        usage: null,
        followups: null,
        startMeta: null,
      }),
      projectMaterials: {
        list: vi.fn().mockResolvedValue({ projectId: "p-notes", items: [MATERIAL_DOC] }),
        preview: vi.fn(),
      },
    };

    renderWithClient(<HomePage />, client, { withRouter: true });
    const textarea = (await screen.findByRole("combobox", {
      name: "메시지",
    })) as HTMLTextAreaElement;
    expect(screen.queryByTestId("home-project-target-picker")).toBeNull();

    fireEvent.change(textarea, { target: { value: "/pm" } });
    const targetSelect = await screen.findByTestId("home-project-target-select");
    fireEvent.change(targetSelect, { target: { value: "p-notes" } });
    expect(textarea.value).toBe("");
    expect(getDraft(useComposerStore.getState(), orchSession.id).recipient?.id).toBe("p-notes");

    await screen.findByTestId("home-materials-select-mat-event-plan");
    fireEvent.click(screen.getByTestId("home-materials-select-mat-event-plan"));
    expect(getDraft(useComposerStore.getState(), orchSession.id).text).toContain(
      "가을 행사 기획안",
    );

    fireEvent.keyDown(textarea, { key: "Enter" });
    await waitFor(() => {
      expect(sendHomeProjectRequest).toHaveBeenCalledTimes(1);
    });
    expect(sendHomeProjectRequest.mock.calls[0]?.[0]?.materialRef).toEqual({
      id: "mat-event-plan",
      projectId: "p-notes",
      sha256: SHA_V1,
      kind: "document",
    });
  });

  it("localizes relative time in Korean and avoids duplicate filename when title equals relPath", async () => {
    const now = Date.parse("2026-12-14T12:00:00Z");
    expect(agoLocalized("2026-12-14T11:59:40Z", "ko", now)).toBe("방금 전");
    expect(agoLocalized("2026-12-14T11:57:00Z", "ko", now)).toBe("3분 전");
    expect(agoLocalized("2026-12-14T10:00:00Z", "ko", now)).toBe("2시간 전");
    expect(agoLocalized("2026-12-13T12:00:00Z", "ko", now)).toBe("어제");
    expect(agoLocalized("2026-12-09T12:00:00Z", "ko", now)).toBe("5일 전");
    expect(agoLocalized("2026-12-14T11:59:40Z", "en", now)).toBe("just now");

    expect(formatMaterialLabel("guests.txt", "guests.txt")).toBe("guests.txt");
    expect(formatMaterialLabel("가을 행사 기획안", "docs/event-plan.md")).toBe(
      "가을 행사 기획안 (docs/event-plan.md)",
    );
    expect(
      buildMaterialDraftPrompt("ko", { title: "guests.txt", relPath: "guests.txt" }),
    ).not.toContain("(guests.txt)");
    expect(
      buildMaterialDraftPrompt("ko", { title: "가을 행사 기획안", relPath: "docs/event-plan.md" }),
    ).toContain("(docs/event-plan.md)");

    const base = createMockClient();
    const baseSnap = await base.getSnapshot();
    const template = baseSnap.projects[0];
    if (!template) throw new Error("expected mock project");
    const localProject = makeLocalProject(template, "p-notes", "행사 준비", "/work/event");
    const sameNameItem: ProjectMaterialItem = {
      ...MATERIAL_NOTES,
      materialId: "mat-same-name",
      title: "guests.txt",
      relPath: "guests.txt",
      mtime: new Date().toISOString(),
    };
    const client: CodeDenClient = {
      ...base,
      getSnapshot: async () => ({
        ...baseSnap,
        projects: [localProject],
        sessions: [],
        roleSessions: { orchestrator: null, pms: {} },
        capabilities: makePhaseBCapabilities({ materials: true, materialRefGuard: true }),
      }),
      projectMaterials: {
        list: vi.fn().mockResolvedValue({ projectId: "p-notes", items: [sameNameItem] }),
        preview: vi.fn(),
      },
    };

    renderWithClient(<PmPage projectId="p-notes" />, client);
    const card = await screen.findByTestId("pm-materials-card-mat-same-name");
    expect(card.textContent).toContain("방금 전");
    expect(card.textContent).not.toContain("just now");
    expect(card.textContent?.match(/guests\.txt/g)).toHaveLength(1);

    fireEvent.click(screen.getByTestId("pm-materials-select-mat-same-name"));
    const pill = screen.getByTestId("pm-material-draft-pill");
    expect(pill.textContent).toContain("guests.txt");
    expect(pill.textContent).not.toContain("guests.txt (guests.txt)");
  });
});

describe("Issue #1194 Phase B Web: B2 1:1 bot result-card checklist persistence", () => {
  it("hydrates, persists across unmount/remount, never calls genui/submit, and rolls back on 403/409", async () => {
    const persisted = new Map<string, boolean>([
      ["item-venue", false],
      ["item-catering", true],
    ]);
    const buildResponse = (): BotResultChecklistResponse => ({
      botId: "bot-event",
      blockId: "blk-event-checklist",
      conversationId: "conv-event-1",
      items: Array.from(persisted.entries()).map(([itemId, checked]) => ({
        itemId,
        checked,
        updatedAt: "2026-12-14T06:20:00Z",
      })),
      isRunDoneTruth: false,
      createsApproval: false,
    });
    const onSubmitGenUiForm = vi.fn();
    const onLoadResultChecklist = vi.fn(
      async (): Promise<BotResultChecklistResult> => ({
        ok: true,
        checklist: buildResponse(),
      }),
    );
    const patchCalls: PatchBotResultChecklistItemRequest[] = [];
    let nextPatchError: { statusCode: number; code: string; error: string } | null = null;
    const onToggleResultChecklistItem = vi.fn(
      async (
        _botId: string,
        _blockId: string,
        itemId: string,
        body: PatchBotResultChecklistItemRequest,
      ): Promise<BotResultChecklistResult> => {
        patchCalls.push(body);
        if (nextPatchError) {
          const err = nextPatchError;
          nextPatchError = null;
          return { ok: false, ...err };
        }
        persisted.set(itemId, body.checked);
        return { ok: true, checklist: buildResponse() };
      },
    );

    const client = makeBotClient(makePhaseBCapabilities({ resultChecklists: true }));
    const view = renderWithClient(
      <BotWorkspace
        bots={[SAMPLE_BOT]}
        rooms={[]}
        studios={[]}
        needsYouCards={[]}
        afProjects={[]}
        onDispatchTicket={() => {}}
        selectedBotId="bot-event"
        activeConversationId="conv-event-1"
        genUiBlocks={[SAMPLE_CHECKLIST_GENUI_ROW]}
        onSubmitGenUiForm={onSubmitGenUiForm}
        onLoadResultChecklist={onLoadResultChecklist}
        onToggleResultChecklistItem={onToggleResultChecklistItem}
      />,
      client,
    );

    const venueSwitch = await screen.findByRole("switch", { name: "장소 계약 확인" });
    const cateringSwitch = await screen.findByRole("switch", { name: "다과 주문 확정" });
    await waitFor(() => {
      expect(cateringSwitch.getAttribute("aria-checked")).toBe("true");
    });
    expect(venueSwitch.getAttribute("aria-checked")).toBe("false");

    const toggleGroup = screen
      .getByTestId("bot-genui-mount")
      .querySelector('[data-slot="genui-toggle-group"]');
    expect(toggleGroup?.getAttribute("data-is-run-done-truth")).toBe("false");
    expect(toggleGroup?.getAttribute("data-creates-approval")).toBe("false");
    expect(screen.getByTestId("bot-checklist-non-truth-note").textContent).toContain("run.done");

    fireEvent.click(venueSwitch);
    await waitFor(() => {
      expect(venueSwitch.getAttribute("aria-checked")).toBe("true");
    });
    expect(patchCalls[0]).toEqual({ checked: true, conversationId: "conv-event-1" });
    expect("label" in (patchCalls[0] ?? {})).toBe(false);
    expect(onSubmitGenUiForm).not.toHaveBeenCalled();

    view.unmount();

    renderWithClient(
      <BotWorkspace
        bots={[SAMPLE_BOT]}
        rooms={[]}
        studios={[]}
        needsYouCards={[]}
        afProjects={[]}
        onDispatchTicket={() => {}}
        selectedBotId="bot-event"
        activeConversationId="conv-event-1"
        genUiBlocks={[SAMPLE_CHECKLIST_GENUI_ROW]}
        onSubmitGenUiForm={onSubmitGenUiForm}
        onLoadResultChecklist={onLoadResultChecklist}
        onToggleResultChecklistItem={onToggleResultChecklistItem}
      />,
      client,
    );

    const remountedVenue = await screen.findByRole("switch", { name: "장소 계약 확인" });
    await waitFor(() => {
      expect(remountedVenue.getAttribute("aria-checked")).toBe("true");
    });

    nextPatchError = {
      statusCode: 409,
      code: "checklist_approval_block_conflict",
      error: "approval block conflict",
    };
    fireEvent.click(remountedVenue);
    const conflictErr = await screen.findByTestId("bot-checklist-error");
    expect(conflictErr.getAttribute("data-error-code")).toBe("checklist_approval_block_conflict");
    expect(remountedVenue.getAttribute("aria-checked")).toBe("true");

    nextPatchError = {
      statusCode: 403,
      code: "readonly_forbidden",
      error: "readonly token",
    };
    fireEvent.click(remountedVenue);
    const readonlyErr = await screen.findByTestId("bot-checklist-error");
    expect(readonlyErr.getAttribute("data-error-code")).toBe("readonly_forbidden");
    expect(remountedVenue.getAttribute("aria-checked")).toBe("true");
    expect((remountedVenue as HTMLButtonElement).disabled).toBe(true);
    expect(onSubmitGenUiForm).not.toHaveBeenCalled();
  });

  it("does not call checklist endpoints or genui/submit when bots.result_checklists is unavailable", async () => {
    const onLoadResultChecklist = vi.fn();
    const onToggleResultChecklistItem = vi.fn();
    const onSubmitGenUiForm = vi.fn();
    const client = makeBotClient(makePhaseBCapabilities({ resultChecklists: false }));

    renderWithClient(
      <BotWorkspace
        bots={[SAMPLE_BOT]}
        rooms={[]}
        studios={[]}
        needsYouCards={[]}
        afProjects={[]}
        onDispatchTicket={() => {}}
        selectedBotId="bot-event"
        genUiBlocks={[SAMPLE_CHECKLIST_GENUI_ROW]}
        onSubmitGenUiForm={onSubmitGenUiForm}
        onLoadResultChecklist={onLoadResultChecklist}
        onToggleResultChecklistItem={onToggleResultChecklistItem}
      />,
      client,
    );

    const venueSwitch = await screen.findByRole("switch", { name: "장소 계약 확인" });
    fireEvent.click(venueSwitch);
    expect(onLoadResultChecklist).not.toHaveBeenCalled();
    expect(onToggleResultChecklistItem).not.toHaveBeenCalled();
    expect(onSubmitGenUiForm).not.toHaveBeenCalled();
    expect(screen.queryByTestId("bot-checklist-non-truth-note")).toBeNull();
  });

  it("preserves both items when two checklist toggles resolve out of order", async () => {
    const client = makeBotClient(
      makePhaseBCapabilities({ materials: true, materialRefGuard: true, resultChecklists: true }),
    );
    const onLoad = vi.fn().mockResolvedValue({
      ok: true as const,
      checklist: {
        botId: "bot-event",
        blockId: "blk-event-checklist",
        conversationId: "conv-event-1",
        items: [
          { itemId: "item-venue", checked: false, updatedAt: "2026-12-14T06:20:00Z" },
          { itemId: "item-catering", checked: false, updatedAt: "2026-12-14T06:20:00Z" },
        ],
        isRunDoneTruth: false,
        createsApproval: false,
      },
    });
    const resolvers: Record<string, (value: BotResultChecklistResult) => void> = {};
    const onToggle = vi.fn(
      (
        _botId: string,
        _blockId: string,
        itemId: string,
        _body: PatchBotResultChecklistItemRequest,
      ) =>
        new Promise<BotResultChecklistResult>((resolve) => {
          resolvers[itemId] = resolve;
        }),
    );

    renderWithClient(
      <BotWorkspace
        bots={[SAMPLE_BOT]}
        rooms={[]}
        studios={[]}
        needsYouCards={[]}
        afProjects={[]}
        onDispatchTicket={() => {}}
        selectedBotId="bot-event"
        activeConversationId="conv-event-1"
        genUiBlocks={[SAMPLE_CHECKLIST_GENUI_ROW]}
        onLoadResultChecklist={onLoad}
        onToggleResultChecklistItem={onToggle}
      />,
      client,
    );

    const venueSwitch = await screen.findByRole("switch", { name: "장소 계약 확인" });
    const cateringSwitch = await screen.findByRole("switch", { name: "다과 주문 확정" });
    await waitFor(() => {
      expect(venueSwitch.getAttribute("aria-checked")).toBe("false");
      expect(cateringSwitch.getAttribute("aria-checked")).toBe("false");
    });

    fireEvent.click(venueSwitch);
    fireEvent.click(cateringSwitch);
    expect(venueSwitch.getAttribute("aria-checked")).toBe("true");
    expect(cateringSwitch.getAttribute("aria-checked")).toBe("true");

    await act(async () => {
      resolvers["item-catering"]?.({
        ok: true,
        checklist: {
          botId: "bot-event",
          blockId: "blk-event-checklist",
          conversationId: "conv-event-1",
          items: [
            { itemId: "item-venue", checked: false, updatedAt: "2026-12-14T06:20:01Z" },
            { itemId: "item-catering", checked: true, updatedAt: "2026-12-14T06:20:02Z" },
          ],
          isRunDoneTruth: false,
          createsApproval: false,
        },
      });
    });
    expect(venueSwitch.getAttribute("aria-checked")).toBe("true");
    expect(cateringSwitch.getAttribute("aria-checked")).toBe("true");

    await act(async () => {
      resolvers["item-venue"]?.({
        ok: true,
        checklist: {
          botId: "bot-event",
          blockId: "blk-event-checklist",
          conversationId: "conv-event-1",
          items: [
            { itemId: "item-venue", checked: true, updatedAt: "2026-12-14T06:20:01Z" },
            { itemId: "item-catering", checked: false, updatedAt: "2026-12-14T06:20:00Z" },
          ],
          isRunDoneTruth: false,
          createsApproval: false,
        },
      });
    });
    expect(venueSwitch.getAttribute("aria-checked")).toBe("true");
    expect(cateringSwitch.getAttribute("aria-checked")).toBe("true");
  });

  async function renderServerChecklist() {
    const server = new Map<string, boolean>([
      ["item-venue", false],
      ["item-catering", true],
    ]);
    const readServer = (): BotResultChecklistResult => ({
      ok: true,
      checklist: {
        botId: "bot-event",
        blockId: "blk-event-checklist",
        conversationId: "conv-event-1",
        items: Array.from(server.entries()).map(([itemId, checked]) => ({
          itemId,
          checked,
          updatedAt: "2026-12-14T06:20:00Z",
        })),
        isRunDoneTruth: false,
        createsApproval: false,
      },
    });
    const onLoad = vi.fn(async (): Promise<BotResultChecklistResult> => readServer());
    const patches: Array<{
      readonly itemId: string;
      readonly checked: boolean;
      readonly settle: (result: BotResultChecklistResult) => void;
    }> = [];
    const onToggle = vi.fn(
      (
        _botId: string,
        _blockId: string,
        itemId: string,
        body: PatchBotResultChecklistItemRequest,
      ) =>
        new Promise<BotResultChecklistResult>((resolve) => {
          patches.push({ itemId, checked: body.checked, settle: resolve });
        }),
    );
    const view = renderWithClient(
      <BotWorkspace
        bots={[SAMPLE_BOT]}
        rooms={[]}
        studios={[]}
        needsYouCards={[]}
        afProjects={[]}
        onDispatchTicket={() => {}}
        selectedBotId="bot-event"
        activeConversationId="conv-event-1"
        genUiBlocks={[SAMPLE_CHECKLIST_GENUI_ROW]}
        onLoadResultChecklist={onLoad}
        onToggleResultChecklistItem={onToggle}
      />,
      makeBotClient(makePhaseBCapabilities({ resultChecklists: true })),
    );
    const venue = await screen.findByRole("switch", { name: "장소 계약 확인" });
    const catering = await screen.findByRole("switch", { name: "다과 주문 확정" });
    await waitFor(() => {
      expect(catering.getAttribute("aria-checked")).toBe("true");
    });
    expect(venue.getAttribute("aria-checked")).toBe("false");

    const runAndFlush = (action: () => void) =>
      act(async () => {
        action();
        await new Promise((resolve) => setTimeout(resolve, 0));
      });
    const refetch = () =>
      runAndFlush(() => {
        void view.queryClient.invalidateQueries({ queryKey: ["bot-result-checklist"] });
      });
    const shownErrorCode = () =>
      screen.queryByTestId("bot-checklist-error")?.getAttribute("data-error-code");
    return {
      server,
      readServer,
      onLoad,
      onToggle,
      patches,
      venue,
      catering,
      runAndFlush,
      refetch,
      shownErrorCode,
      queryClient: view.queryClient,
    };
  }

  const CONFLICT: BotResultChecklistResult = {
    ok: false,
    error: "approval block conflict",
    statusCode: 409,
    code: "checklist_approval_block_conflict",
  };
  const READ_ONLY: BotResultChecklistResult = {
    ok: false,
    error: "readonly token",
    statusCode: 403,
    code: "readonly_forbidden",
  };

  it("keeps a rejected item's notice and a sibling's saved value when both settle in the same tick", async () => {
    const { server, readServer, patches, venue, catering, runAndFlush, shownErrorCode } =
      await renderServerChecklist();

    fireEvent.click(venue);
    fireEvent.click(catering);
    server.set("item-catering", false);
    await runAndFlush(() => {
      patches[0]?.settle(CONFLICT);
      patches[1]?.settle(readServer());
    });

    expect(shownErrorCode()).toBe("checklist_approval_block_conflict");
    expect(venue.getAttribute("aria-checked")).toBe("false");
    expect(catering.getAttribute("aria-checked")).toBe("false");
  });

  it("keeps the checklist blocked when another item fails after readonly_forbidden", async () => {
    const { patches, venue, catering, runAndFlush, shownErrorCode } = await renderServerChecklist();

    fireEvent.click(venue);
    fireEvent.click(catering);
    await runAndFlush(() => patches[0]?.settle(READ_ONLY));
    await runAndFlush(() =>
      patches[1]?.settle({ ok: false, error: "server error", statusCode: 500 }),
    );

    expect(shownErrorCode()).toBe("readonly_forbidden");
    expect((venue as HTMLButtonElement).disabled).toBe(true);
    expect((catering as HTMLButtonElement).disabled).toBe(true);
  });

  it("blocks the checklist when the refetch after a lost toggle response is read-only", async () => {
    const { onLoad, patches, venue, runAndFlush, shownErrorCode } = await renderServerChecklist();
    onLoad.mockImplementation(async () => READ_ONLY);

    fireEvent.click(venue);
    await runAndFlush(() => patches[0]?.settle({ ok: false, error: "unreachable" }));

    expect(shownErrorCode()).toBe("readonly_forbidden");
    expect((venue as HTMLButtonElement).disabled).toBe(true);
  });

  it("keeps a definite 409 notice when the refetched value equals the requested value", async () => {
    const { server, patches, venue, runAndFlush, shownErrorCode } = await renderServerChecklist();

    fireEvent.click(venue);
    server.set("item-venue", true);
    await runAndFlush(() => patches[0]?.settle(CONFLICT));

    expect(venue.getAttribute("aria-checked")).toBe("true");
    expect(shownErrorCode()).toBe("checklist_approval_block_conflict");

    fireEvent.click(venue);
    expect(screen.queryByTestId("bot-checklist-error")).toBeNull();
  });

  it("does not let a slow earlier settlement of one item overwrite its later toggle", async () => {
    const { server, readServer, onToggle, patches, venue, catering, runAndFlush, queryClient } =
      await renderServerChecklist();
    let finishSlowCancel: () => void = () => {};
    const slowCancel = new Promise<void>((resolve) => {
      finishSlowCancel = resolve;
    });

    fireEvent.click(venue);
    fireEvent.click(catering);
    onToggle.mockImplementationOnce(async (_botId, _blockId, itemId, body) => {
      server.set(itemId, body.checked);
      return readServer();
    });
    fireEvent.click(venue);
    vi.spyOn(queryClient, "cancelQueries").mockImplementationOnce(() => slowCancel);

    server.set("item-venue", true);
    await runAndFlush(() => patches[0]?.settle(readServer()));
    const sendsBeforeSettlement = onToggle.mock.calls.length;
    await runAndFlush(finishSlowCancel);

    expect(venue.getAttribute("aria-checked")).toBe("false");
    expect(sendsBeforeSettlement).toBe(2);
    expect(onToggle).toHaveBeenCalledTimes(3);
  });

  it("does not revert a sibling's saved value when a refetch started by another item is cancelled", async () => {
    const { server, readServer, onLoad, patches, venue, catering, runAndFlush, shownErrorCode } =
      await renderServerChecklist();
    onLoad.mockImplementation(() => new Promise<BotResultChecklistResult>(() => {}));

    fireEvent.click(venue);
    fireEvent.click(catering);
    server.set("item-catering", false);
    await runAndFlush(() => {
      patches[0]?.settle(CONFLICT);
      patches[1]?.settle(readServer());
    });
    expect(catering.getAttribute("aria-checked")).toBe("false");

    fireEvent.click(venue);
    await runAndFlush(() => patches[2]?.settle(CONFLICT));

    expect(catering.getAttribute("aria-checked")).toBe("false");
    expect(venue.getAttribute("aria-checked")).toBe("false");
    expect(shownErrorCode()).toBe("checklist_approval_block_conflict");
  });

  it("shows the saved server value after a checklist toggle response is lost and the client reconnects", async () => {
    const { server, readServer, onLoad, patches, venue, catering, runAndFlush, refetch } =
      await renderServerChecklist();
    let reachable = true;
    onLoad.mockImplementation(async () =>
      reachable ? readServer() : { ok: false, error: "unreachable" },
    );

    fireEvent.click(venue);
    expect(venue.getAttribute("aria-checked")).toBe("true");
    server.set("item-venue", true);
    reachable = false;
    await runAndFlush(() => patches[0]?.settle({ ok: false, error: "unreachable" }));

    const notice = await screen.findByTestId("bot-checklist-error");
    expect(notice.textContent).toBe("체크 상태를 저장하지 못해 이전 상태로 되돌렸습니다.");
    expect(venue.getAttribute("aria-checked")).toBe("false");
    expect(catering.getAttribute("aria-checked")).toBe("true");

    await runAndFlush(() => useConnectionStore.setState({ disconnected: true }));
    expect(catering.getAttribute("aria-checked")).toBe("true");

    reachable = true;
    await runAndFlush(() => useConnectionStore.setState({ disconnected: false }));
    await waitFor(() => {
      expect(venue.getAttribute("aria-checked")).toBe("true");
    });
    expect(catering.getAttribute("aria-checked")).toBe("true");
    expect(screen.queryByTestId("bot-checklist-error")).toBeNull();

    server.set("item-venue", false);
    await refetch();
    await waitFor(() => {
      expect(venue.getAttribute("aria-checked")).toBe("false");
    });
    expect(catering.getAttribute("aria-checked")).toBe("true");
    expect(screen.queryByTestId("bot-checklist-error")).toBeNull();
  });

  it("keeps a read-only checklist blocked even when the server value matches the refused toggle", async () => {
    const { server, patches, venue, runAndFlush, refetch } = await renderServerChecklist();

    fireEvent.click(venue);
    await runAndFlush(() =>
      patches[0]?.settle({
        ok: false,
        error: "readonly token",
        statusCode: 403,
        code: "readonly_forbidden",
      }),
    );
    expect(venue.getAttribute("aria-checked")).toBe("false");

    server.set("item-venue", true);
    await refetch();
    await waitFor(() => {
      expect(venue.getAttribute("aria-checked")).toBe("true");
    });
    expect(screen.getByTestId("bot-checklist-error").getAttribute("data-error-code")).toBe(
      "readonly_forbidden",
    );
    expect((venue as HTMLButtonElement).disabled).toBe(true);
  });

  it("keeps an in-flight checklist toggle against older refetches while other items follow the server", async () => {
    const { server, readServer, onLoad, patches, venue, catering, runAndFlush, refetch } =
      await renderServerChecklist();

    fireEvent.click(venue);
    server.set("item-catering", false);
    await refetch();
    await waitFor(() => {
      expect(catering.getAttribute("aria-checked")).toBe("false");
    });
    expect(venue.getAttribute("aria-checked")).toBe("true");

    const olderRead = readServer();
    let releaseOlderRead: (() => void) | undefined;
    onLoad.mockImplementationOnce(
      () =>
        new Promise<BotResultChecklistResult>((resolve) => {
          releaseOlderRead = () => resolve(olderRead);
        }),
    );
    await refetch();
    expect(releaseOlderRead).toBeDefined();

    server.set("item-venue", true);
    await runAndFlush(() => patches[0]?.settle(readServer()));
    expect(venue.getAttribute("aria-checked")).toBe("true");
    await runAndFlush(() => releaseOlderRead?.());
    expect(venue.getAttribute("aria-checked")).toBe("true");
    expect(catering.getAttribute("aria-checked")).toBe("false");
  });

  it("rolls back a rejected checklist toggle with its notice and still accepts later server values", async () => {
    const { server, readServer, onLoad, patches, venue, catering, runAndFlush, refetch } =
      await renderServerChecklist();
    onLoad.mockImplementation(async () => ({ ok: false, error: "failed", statusCode: 500 }));

    fireEvent.click(venue);
    expect(venue.getAttribute("aria-checked")).toBe("true");
    await runAndFlush(() =>
      patches[0]?.settle({
        ok: false,
        error: "approval block conflict",
        statusCode: 409,
        code: "checklist_approval_block_conflict",
      }),
    );

    const notice = await screen.findByTestId("bot-checklist-error");
    expect(notice.getAttribute("data-error-code")).toBe("checklist_approval_block_conflict");
    expect(venue.getAttribute("aria-checked")).toBe("false");
    expect(catering.getAttribute("aria-checked")).toBe("true");

    server.set("item-catering", false);
    onLoad.mockImplementation(async () => readServer());
    await refetch();
    await waitFor(() => {
      expect(catering.getAttribute("aria-checked")).toBe("false");
    });
    expect(venue.getAttribute("aria-checked")).toBe("false");
    expect(screen.getByTestId("bot-checklist-error").getAttribute("data-error-code")).toBe(
      "checklist_approval_block_conflict",
    );

    server.set("item-venue", true);
    await refetch();
    await waitFor(() => {
      expect(venue.getAttribute("aria-checked")).toBe("true");
    });
    expect(screen.getByTestId("bot-checklist-error").getAttribute("data-error-code")).toBe(
      "checklist_approval_block_conflict",
    );
  });

  it("shows a checklist change from another device after a local toggle was saved", async () => {
    const { server, readServer, patches, venue, catering, runAndFlush, refetch } =
      await renderServerChecklist();

    fireEvent.click(venue);
    server.set("item-venue", true);
    await runAndFlush(() => patches[0]?.settle(readServer()));
    expect(venue.getAttribute("aria-checked")).toBe("true");

    server.set("item-venue", false);
    server.set("item-catering", false);
    await refetch();
    await waitFor(() => {
      expect(venue.getAttribute("aria-checked")).toBe("false");
      expect(catering.getAttribute("aria-checked")).toBe("false");
    });
  });

  it("sends repeated toggles of one checklist item in order and rolls back to the last saved value", async () => {
    const { server, readServer, patches, venue, catering, runAndFlush } =
      await renderServerChecklist();
    const venuePatches = () => patches.filter((patch) => patch.itemId === "item-venue");

    fireEvent.click(venue);
    fireEvent.click(catering);
    fireEvent.click(venue);
    expect(venue.getAttribute("aria-checked")).toBe("false");
    expect(venuePatches().map((patch) => patch.checked)).toEqual([true]);

    server.set("item-venue", true);
    await runAndFlush(() => venuePatches()[0]?.settle(readServer()));
    expect(venuePatches().map((patch) => patch.checked)).toEqual([true, false]);
    expect(venue.getAttribute("aria-checked")).toBe("false");

    await runAndFlush(() =>
      venuePatches()[1]?.settle({
        ok: false,
        error: "forbidden",
        statusCode: 403,
        code: "forbidden",
      }),
    );
    expect(venue.getAttribute("aria-checked")).toBe("true");
    expect(catering.getAttribute("aria-checked")).toBe("false");
    expect(screen.getByTestId("bot-checklist-error").getAttribute("data-error-code")).toBe(
      "forbidden",
    );

    server.set("item-catering", false);
    await runAndFlush(() =>
      patches.find((patch) => patch.itemId === "item-catering")?.settle(readServer()),
    );
    expect(venue.getAttribute("aria-checked")).toBe("true");
    expect(catering.getAttribute("aria-checked")).toBe("false");
    expect(screen.getByTestId("bot-checklist-error").getAttribute("data-error-code")).toBe(
      "forbidden",
    );
  });
});

describe("Issue #1193 Web Localization: 390 /new Korean mode zero English leaks", () => {
  it("renders Korean labels for Project folder, Default (recommended), Medium, Auto, and Plan in ko mode", async () => {
    const base = createMockClient();
    const baseSnap = await base.getSnapshot();
    const template = baseSnap.projects[0];
    if (!template) throw new Error("expected mock project");
    const localProject = makeLocalProject(template, "p-ko-new", "글쓰기 폴더", "/work/writing");
    const baseProvider = baseSnap.runner.providers[0];
    if (!baseProvider) throw new Error("expected mock provider");
    const claudeProvider = {
      ...baseProvider,
      id: "claude",
      displayName: "Claude Code",
      models: [
        {
          id: "default",
          label: "Default (recommended)",
          efforts: ["low", "medium", "high"] as ("low" | "medium" | "high")[],
          defaultEffort: "medium" as const,
          isDefault: true,
        },
      ],
      capabilities: {
        ...baseProvider.capabilities,
        reasoningEffort: true,
        readOnly: true,
        planMode: true,
        liveAutonomy: true,
      },
    };
    const client: CodeDenClient = {
      ...base,
      getSnapshot: async () => ({
        ...baseSnap,
        projects: [localProject],
        sessions: [],
        runner: { ...baseSnap.runner, providers: [claudeProvider] },
        settings: {
          ...baseSnap.settings,
          autonomy: { ...baseSnap.settings.autonomy, default: "auto" },
          providers: {
            ...baseSnap.settings.providers,
            agent: { provider: "claude", model: "default", effort: "medium" },
          },
        },
      }),
    };

    const view = renderWithClient(<NewSessionPage projectId="p-ko-new" />, client, {
      withRouter: true,
    });
    const page = await screen.findByTestId("new-session");
    const fullText = page.textContent ?? "";

    expect(fullText).toContain("프로젝트 폴더");
    expect(fullText).toContain("기본 (권장)");
    expect(fullText).toContain("보통");
    expect(fullText).toContain("자동");
    expect(fullText).toContain("계획");

    expect(fullText).not.toContain("Project folder");
    expect(fullText).not.toContain("Default (recommended)");
    expect(fullText).not.toContain("Medium");
    expect(fullText).not.toContain("Auto");
    expect(fullText).not.toContain("Plan");

    act(() => useLocaleStore.getState().setLanguage("en"));
    await waitFor(() => {
      const enText = view.container.textContent ?? "";
      expect(enText).toContain("Project folder");
      expect(enText).toContain("Default (recommended)");
      expect(enText).toContain("Medium");
      expect(enText).toContain("Auto");
      expect(enText).toContain("Plan");
    });
  });
});

describe("Unified #1194 Phase B + #1204 Express assembly invariants", () => {
  it("keeps session toggle_group read-only while bots.result_checklists is enabled, persists 1:1 bot checklist via PATCH, and preserves Express ChoicePicker/Form submit, retry, and read-only replay", async () => {
    const persisted = new Map<string, boolean>([
      ["item-venue", false],
      ["item-catering", true],
    ]);
    const buildChecklistJson = (): BotResultChecklistResponse => ({
      botId: "bot-event",
      blockId: "blk-event-checklist",
      conversationId: "conv-event-1",
      items: Array.from(persisted.entries()).map(([itemId, checked]) => ({
        itemId,
        checked,
        updatedAt: "2026-12-14T06:30:00Z",
      })),
      isRunDoneTruth: false,
      createsApproval: false,
    });

    const checklistRequests: Array<{ method: string; url: string; body?: unknown }> = [];
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      const method = (init?.method ?? "GET").toUpperCase();
      if (url.includes("/result-checklists")) {
        const parsedBody =
          typeof init?.body === "string"
            ? (JSON.parse(init.body) as { checked?: boolean })
            : undefined;
        checklistRequests.push({ method, url, body: parsedBody });
        if (method === "PATCH") {
          const match = url.match(/\/items\/([^/?]+)$/);
          const itemId = match ? decodeURIComponent(match[1] ?? "") : "";
          if (itemId && typeof parsedBody?.checked === "boolean") {
            persisted.set(itemId, parsedBody.checked);
          }
        }
        return new Response(JSON.stringify(buildChecklistJson()), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      return new Response(JSON.stringify({}), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });

    try {
      let releaseSend: (() => void) | undefined;
      let shouldFailSend = true;
      const sendMessage = vi.fn(
        () =>
          new Promise<void>((resolveSend, rejectSend) => {
            releaseSend = () =>
              shouldFailSend ? rejectSend(new Error("transient")) : resolveSend();
          }),
      );
      const baseBotClient = makeBotClient(makePhaseBCapabilities({ resultChecklists: true }));
      const unifiedClient: CodeDenClient = { ...baseBotClient, sendMessage };

      const sessionToggleSurface = {
        version: "1.0",
        surfaceId: "s-toggle:0",
        catalogId: "agentflow.a2ui.v1",
        root: "root",
        components: [
          { id: "root", component: "Card", child: "col" },
          { id: "col", component: "Column", children: ["t0", "cb0"] },
          { id: "t0", component: "Text", text: "세션 체크리스트" },
          {
            id: "cb0",
            component: "CheckBox",
            label: "세션 사전 점검",
            value: { "@path": "/checked" },
          },
        ],
        dataModel: { checked: false },
      };
      const sessionToggleMsg = AssistantMessageItem.parse({
        id: "msg-toggle",
        status: "completed",
        kind: "assistant_message",
        text: '<a2ui>\n$/checked = false\nroot = Card(Column([Text("세션 체크리스트"), CheckBox("세션 사전 점검", $/checked)]))\n</a2ui>',
        genuiBlocks: [
          {
            blockId: "s-toggle:0",
            fenceIndex: 0,
            a2ui: sessionToggleSurface,
            block: sessionToggleSurface,
          },
        ],
      });

      const toggleView = renderWithClient(
        <AssistantMessage item={sessionToggleMsg} streaming={false} sessionId="s-1" current />,
        unifiedClient,
      );
      const sessionSurface = screen.getByTestId("session-inline-decision");
      const sessionFrame = sessionSurface.querySelector('[data-slot="genui-frame"]') as HTMLElement;
      expect(sessionFrame.getAttribute("data-readonly")).toBe("true");
      const sessionSwitch = within(sessionSurface).getByRole("switch", {
        name: "세션 사전 점검",
      }) as HTMLButtonElement;
      expect(sessionSwitch.disabled).toBe(true);
      expect(sessionSwitch.getAttribute("aria-checked")).toBe("false");
      fireEvent.click(sessionSwitch);
      expect(sessionSwitch.getAttribute("aria-checked")).toBe("false");
      expect(sendMessage).not.toHaveBeenCalled();
      expect(checklistRequests).toHaveLength(0);
      toggleView.unmount();

      const botView = renderWithClient(
        <BotWorkspace
          bots={[SAMPLE_BOT]}
          rooms={[]}
          studios={[]}
          needsYouCards={[]}
          afProjects={[]}
          onDispatchTicket={() => {}}
          selectedBotId="bot-event"
          activeConversationId="conv-event-1"
          genUiBlocks={[SAMPLE_CHECKLIST_GENUI_ROW]}
        />,
        unifiedClient,
      );
      const botVenueSwitch = (await screen.findByRole("switch", {
        name: "장소 계약 확인",
      })) as HTMLButtonElement;
      const botCateringSwitch = (await screen.findByRole("switch", {
        name: "다과 주문 확정",
      })) as HTMLButtonElement;
      await waitFor(() => {
        expect(botCateringSwitch.getAttribute("aria-checked")).toBe("true");
      });
      expect(botVenueSwitch.disabled).toBe(false);
      const botToggleGroup = screen
        .getByTestId("bot-genui-mount")
        .querySelector('[data-slot="genui-toggle-group"]');
      expect(botToggleGroup?.getAttribute("data-is-run-done-truth")).toBe("false");
      expect(botToggleGroup?.getAttribute("data-creates-approval")).toBe("false");

      fireEvent.click(botVenueSwitch);
      await waitFor(() => {
        expect(botVenueSwitch.getAttribute("aria-checked")).toBe("true");
      });
      expect(
        checklistRequests.some(
          (req) =>
            req.method === "PATCH" &&
            req.url.endsWith(
              "/api/bots/bot-event/result-checklists/blk-event-checklist/items/item-venue",
            ) &&
            JSON.stringify(req.body) ===
              JSON.stringify({ checked: true, conversationId: "conv-event-1" }),
        ),
      ).toBe(true);
      expect(sendMessage).not.toHaveBeenCalled();
      botView.unmount();

      const expressChoiceSurface = {
        version: "1.0",
        surfaceId: "s-choice:0",
        catalogId: "agentflow.a2ui.v1",
        root: "root",
        components: [
          { id: "root", component: "Card", child: "col" },
          { id: "col", component: "Column", children: ["t0", "cp0", "btn0"] },
          { id: "t0", component: "Text", text: "배포 전략 선택", variant: "h2" },
          {
            id: "cp0",
            component: "ChoicePicker",
            options: [
              { id: "canary", label: "카나리 배포" },
              { id: "bluegreen", label: "블루그린 배포" },
            ],
            value: { "@path": "/selected" },
          },
          {
            id: "btn0",
            component: "Button",
            child: "btn0_lbl",
            action: {
              event: { name: "choice.submit", context: { selected: { "@path": "/selected" } } },
            },
          },
          { id: "btn0_lbl", component: "Text", text: "계속" },
        ],
        dataModel: { selected: "" },
      };
      const expressFormSurface = {
        version: "1.0",
        surfaceId: "s-form:1",
        catalogId: "agentflow.a2ui.v1",
        root: "root",
        components: [
          { id: "root", component: "Card", child: "col" },
          { id: "col", component: "Column", children: ["t0", "tf0", "btn0"] },
          { id: "t0", component: "Text", text: "배포 정보" },
          { id: "tf0", component: "TextField", label: "환경", value: { "@path": "/env" } },
          {
            id: "btn0",
            component: "Button",
            child: "btn0_lbl",
            action: { event: { name: "form.submit" } },
          },
          { id: "btn0_lbl", component: "Text", text: "보내기" },
        ],
        dataModel: { env: "" },
      };
      const expressCombinedMsg = AssistantMessageItem.parse({
        id: "msg-express",
        status: "completed",
        kind: "assistant_message",
        text: [
          '<a2ui>\n$/selected = ""\nroot = Card(Column([Text("배포 전략 선택", "h2"), ChoicePicker([{ id: "canary", label: "카나리 배포" }, { id: "bluegreen", label: "블루그린 배포" }], $/selected), Button(Text("계속"), action=Event("choice.submit", { selected: $/selected }))]))\n</a2ui>',
          '<a2ui>\n$/env = ""\nroot = Card(Column([Text("배포 정보"), TextField("환경", $/env), Button(Text("보내기"), action=Event("form.submit"))]))\n</a2ui>',
        ].join("\n"),
        genuiBlocks: [
          {
            blockId: "s-choice:0",
            fenceIndex: 0,
            a2ui: expressChoiceSurface,
            block: expressChoiceSurface,
          },
          {
            blockId: "s-form:1",
            fenceIndex: 1,
            a2ui: expressFormSurface,
            block: expressFormSurface,
          },
        ],
      });

      const expressView = renderWithClient(
        <AssistantMessage item={expressCombinedMsg} streaming={false} sessionId="s-1" current />,
        unifiedClient,
      );
      const expressSurface = screen.getByTestId("session-inline-decision");
      const confirmBtn = within(expressSurface).getByRole("button", {
        name: "계속",
      }) as HTMLButtonElement;
      const formInput = within(expressSurface).getByRole("textbox") as HTMLInputElement;
      const formSubmit = within(expressSurface).getByRole("button", {
        name: "보내기",
      }) as HTMLButtonElement;

      fireEvent.click(within(expressSurface).getByRole("button", { name: /카나리 배포/ }));
      fireEvent.change(formInput, { target: { value: "staging-eu" } });
      expect(sendMessage).not.toHaveBeenCalled();

      fireEvent.click(confirmBtn);
      fireEvent.click(confirmBtn);
      await waitFor(() =>
        expect(sendMessage).toHaveBeenCalledWith("s-1", { text: "카나리 배포" }, "send"),
      );
      expect(sendMessage).toHaveBeenCalledTimes(1);
      releaseSend?.();
      await waitFor(() => expect(expressSurface.textContent).toContain("전송하지 못했습니다"));

      shouldFailSend = false;
      fireEvent.click(confirmBtn);
      await waitFor(() => expect(sendMessage).toHaveBeenCalledTimes(2));
      releaseSend?.();
      await waitFor(() => expect(expressSurface.textContent).toContain("전송됨"));
      expect(confirmBtn.disabled).toBe(true);

      shouldFailSend = true;
      fireEvent.click(formSubmit);
      fireEvent.click(formSubmit);
      await waitFor(() =>
        expect(sendMessage).toHaveBeenCalledWith(
          "s-1",
          { text: "배포 정보\n환경: staging-eu" },
          "send",
        ),
      );
      expect(sendMessage).toHaveBeenCalledTimes(3);
      releaseSend?.();
      await waitFor(() => expect(formSubmit.disabled).toBe(false));

      shouldFailSend = false;
      fireEvent.click(formSubmit);
      await waitFor(() => expect(sendMessage).toHaveBeenCalledTimes(4));
      releaseSend?.();
      await waitFor(() => expect(formSubmit.disabled).toBe(true));
      expressView.unmount();

      const replayView = renderWithClient(
        <AssistantMessage
          item={expressCombinedMsg}
          streaming={false}
          sessionId="s-1"
          current={false}
        />,
        unifiedClient,
      );
      const replaySurface = screen.getByTestId("session-inline-decision");
      const replayFrames = Array.from(replaySurface.querySelectorAll('[data-slot="genui-frame"]'));
      expect(replayFrames).toHaveLength(2);
      expect(replayFrames.every((el) => el.getAttribute("data-readonly") === "true")).toBe(true);
      const replayConfirm = within(replaySurface).getByRole("button", {
        name: "계속",
      }) as HTMLButtonElement;
      const replaySubmit = within(replaySurface).getByRole("button", {
        name: "보내기",
      }) as HTMLButtonElement;
      const replayInput = within(replaySurface).getByRole("textbox") as HTMLInputElement;
      expect(replayConfirm.disabled).toBe(true);
      expect(replaySubmit.disabled).toBe(true);
      expect(replayInput.disabled).toBe(true);
      fireEvent.click(replayConfirm);
      fireEvent.click(replaySubmit);
      expect(sendMessage).toHaveBeenCalledTimes(4);
      replayView.unmount();
    } finally {
      fetchSpy.mockRestore();
    }
  });
});
