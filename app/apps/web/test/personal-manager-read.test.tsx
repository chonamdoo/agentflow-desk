import type {
  CapabilityState,
  PersonalConnection,
  PersonalManagement,
  Snapshot,
} from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { PersonalManager } from "@/components/channels/personal-manager";
import { ClientProvider } from "@/lib/api";
import { resetPersonalAssistAuthority } from "@/lib/personal-assist-authority";
import { snapshotKey } from "@/lib/snapshot-inbox";
import { useConnectionStore } from "@/stores/connection";
import { liveClient } from "./support/realtime";

type Grant = PersonalConnection["grants"][number];
type Serve = (base: Snapshot) => Snapshot | Promise<Snapshot>;

const conversationId = "conv-1";
const secretSummary = "비밀 메일 요약";
const ready: CapabilityState = { state: "available" };
const mailGrant: Grant = {
  botId: "bot-1",
  contextKind: "direct",
  contextId: conversationId,
  operation: "mail.list",
  valid: true,
};
const flowGrant: Grant = { ...mailGrant, contextKind: "workflow", contextId: "wf-1" };
const workflow = {
  workflowId: "wf-1",
  name: "아침 메일",
  enabled: true,
  definition: {
    steps: [
      {
        kind: "connector_read",
        connectorId: "conn-1",
        operation: "mail.list",
        args: { timeZone: "Asia/Seoul" },
      },
    ],
  },
};

const grantKey = (g: Grant) => [g.botId, g.contextKind, g.contextId, g.operation].join("/");
const grantSaved = /^조회 허용을 저장했습니다/;
const grantRevoked = /^조회 허용을 해제했습니다/;
const directMailListRow = /비공개 대화 conv-1[\s·]+메일 목록/;

function withItems(
  snapshot: Snapshot,
  items: Record<string, CapabilityState>,
  schema = 1,
): Snapshot {
  return { ...snapshot, capabilities: { schema, items } };
}

function withoutCapabilities(snapshot: Snapshot): Snapshot {
  return Object.fromEntries(
    Object.entries(snapshot).filter(([key]) => key !== "capabilities"),
  ) as Snapshot;
}

const connectorRead = (state: CapabilityState) => (snapshot: Snapshot) =>
  withItems(snapshot, {
    "personal_assist.reply_style": ready,
    "personal_assist.connector_read": state,
  });
const availableSnapshot = connectorRead(ready);
const unavailableSnapshot = connectorRead({ state: "unavailable", reason: "disabled" });

const deniedCases = [
  {
    name: "reply_style만 available이고 connector_read 항목이 없음",
    serve: (s: Snapshot) => withItems(s, { "personal_assist.reply_style": ready }),
  },
  { name: "capabilities 자체가 없음", serve: withoutCapabilities },
  {
    name: "capabilities schema를 알 수 없음",
    serve: (s: Snapshot) =>
      withItems(
        s,
        { "personal_assist.reply_style": ready, "personal_assist.connector_read": ready },
        2,
      ),
  },
  { name: "connector_read가 unavailable", serve: unavailableSnapshot },
  {
    name: "connector_read 항목이 손상됨",
    serve: connectorRead({ state: "on" } as unknown as CapabilityState),
  },
];

function management(grants: Grant[]): PersonalManagement {
  return {
    services: [
      {
        kind: "gmail",
        scopes: ["https://www.googleapis.com/auth/gmail.readonly"],
        operations: ["mail.list", "mail.read"],
        configured: true,
      },
    ],
    connections: [
      {
        connectionId: "conn-1",
        connectorId: "personal-gmail",
        kind: "gmail",
        number: 1,
        alias: "업무",
        version: 1,
        status: "readable",
        grants,
        providerStatus: "verified",
      },
    ],
  };
}

function answer(requestId: string) {
  return {
    requestId,
    conversationId,
    summary: secretSummary,
    result: {
      source: "gmail",
      observedAt: "2026-12-22T00:00:00.000Z",
      timeZone: "Asia/Seoul",
      status: "ok",
      items: [
        {
          sender: "boss@example.com",
          subject: "비밀 제목",
          receivedAt: "2026-12-22T09:00:00+09:00",
        },
      ],
      missing: 0,
      nextCursor: null,
    },
  };
}

beforeEach(() => {
  vi.stubGlobal("BroadcastChannel", undefined);
  resetPersonalAssistAuthority();
  useConnectionStore.setState({ auth: "ok", disconnected: false, checkingDrafts: false });
});

afterEach(() => {
  vi.useRealTimers();
  resetPersonalAssistAuthority();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  act(() => useConnectionStore.setState(useConnectionStore.getInitialState()));
});

async function setup(initial: Serve, initialGrants: Grant[] = [mailGrant]) {
  const { snapshot: base, client } = await liveClient();
  let serve = initial;
  let grants = [...initialGrants];
  let gate: Promise<unknown> = Promise.resolve();
  let revokeAtRead: Serve | null = null;
  let disabledSnapshots = 0;
  const getSnapshot = vi.fn(async () => {
    const next = await serve(base);
    if (next.capabilities?.items["personal_assist.connector_read"]?.state !== "available") {
      disabledSnapshots += 1;
    }
    return next;
  });
  client.getSnapshot = getSnapshot;
  const serverAllowsRead = async () =>
    (await serve(base)).capabilities?.items["personal_assist.connector_read"]?.state ===
    "available";
  const readDisabled = () =>
    Response.json(
      {
        error: {
          code: "capability_unavailable",
          reason: "disabled",
          capability: "personal_assist.connector_read",
          message: "Personal connector read is unavailable",
        },
      },
      { status: 503 },
    );

  const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    const body = typeof init?.body === "string" ? JSON.parse(init.body) : {};
    if (url.endsWith("/api/personal-connections/management"))
      return Response.json(management(grants));
    if (url.endsWith("-permission") && method === "PUT") {
      const grant: Grant = {
        botId: body.botId,
        contextKind: body.conversationId ? "direct" : "workflow",
        contextId: body.conversationId ?? body.workflowId,
        operation: body.operation,
        valid: true,
      };
      grants = grants.filter((g) => grantKey(g) !== grantKey(grant));
      if (body.allow) grants = [...grants, grant];
      return Response.json({ allowed: body.allow });
    }
    if (url.endsWith("/api/bots"))
      return Response.json({ bots: [{ botId: "bot-1", displayName: "비서", state: "active" }] });
    if (url.endsWith("/api/bots/bot-1/messages?limit=1")) return Response.json({ conversationId });
    if (url.endsWith("/api/bots/bot-1/workflows")) return Response.json({ workflows: [workflow] });
    if (url.endsWith("/api/bots/bot-1/messages") && method === "POST") {
      if (revokeAtRead) {
        serve = revokeAtRead;
        revokeAtRead = null;
        return readDisabled();
      }
      if (!(await serverAllowsRead())) return readDisabled();
      await gate;
      return Response.json(answer(body.personalRead.requestId));
    }
    if (url.endsWith("/api/bots/bot-1/workflows/wf-1/run") && method === "POST") {
      if (revokeAtRead) {
        serve = revokeAtRead;
        revokeAtRead = null;
        return readDisabled();
      }
      if (!(await serverAllowsRead())) return readDisabled();
      await gate;
      return Response.json({ outcome: { readCount: 3, filteredCount: 1 } });
    }
    throw new Error(`Unexpected fetch: ${method} ${url}`);
  });

  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const renderManager = (mounted: boolean) => (
    <QueryClientProvider client={queryClient}>
      <ClientProvider client={client}>
        {mounted ? <PersonalManager blocked={false} /> : <div data-testid="other-route" />}
      </ClientProvider>
    </QueryClientProvider>
  );
  const view = render(renderManager(true));

  return {
    base,
    getSnapshot,
    serveSnapshot(next: Serve) {
      serve = next;
    },
    revokeAtReadPost(next: Serve = unavailableSnapshot) {
      revokeAtRead = next;
    },
    disabledSnapshots: () => disabledSnapshots,
    holdReads() {
      const held = Promise.withResolvers<void>();
      gate = held.promise;
      return held.resolve;
    },
    reads: () =>
      fetchSpy.mock.calls.filter(
        ([input, init]) =>
          init?.method === "POST" &&
          /\/api\/bots\/bot-1\/(messages|workflows\/wf-1\/run)$/.test(String(input)),
      ),
    permissions: () =>
      fetchSpy.mock.calls
        .filter(([input]) => String(input).endsWith("-permission"))
        .map(([, init]) => JSON.parse(String(init?.body))),
    async refetchSnapshot() {
      await act(async () => {
        await queryClient.refetchQueries({ queryKey: snapshotKey });
      });
    },
    startSnapshotRefetch() {
      return queryClient.refetchQueries({ queryKey: snapshotKey });
    },
    unmountManager() {
      view.rerender(renderManager(false));
    },
    mountManager() {
      view.rerender(renderManager(true));
    },
  };
}

async function enabled(name: string | RegExp) {
  return waitFor(() => {
    const [button] = screen.getAllByRole("button", { name });
    if (!button || button.hasAttribute("disabled"))
      throw new Error(`${String(name)} 버튼이 아직 비활성입니다.`);
    return button;
  });
}

async function revokeButton(row: RegExp) {
  return waitFor(() => {
    const matches = screen
      .getAllByRole("button", { name: "허용 해제" })
      .filter((button) => row.test(button.parentElement?.textContent ?? ""));
    expect(matches).toHaveLength(1);
    const [button] = matches;
    if (!button || button.hasAttribute("disabled"))
      throw new Error(`${String(row)} 허용 해제 버튼이 아직 비활성입니다.`);
    return button;
  });
}

async function openScope() {
  fireEvent.click(await screen.findByRole("button", { name: /Gmail #1/ }));
  fireEvent.click(await enabled("봇 목록 불러오기"));
  await waitFor(() => expect(screen.getByRole("combobox")).toHaveProperty("disabled", false));
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "bot-1" } });
  await screen.findByText("비서 · 비공개 대화 conv-1");
  await enabled("별칭 저장");
}

function expectReadsHidden() {
  expect(screen.queryByRole("button", { name: "메일 목록 조회" })).toBeNull();
  expect(screen.queryByRole("button", { name: "새로 조회" })).toBeNull();
  expect(screen.queryByLabelText("받은편지함 검색어")).toBeNull();
  expect(screen.queryByText(secretSummary)).toBeNull();
  expect(screen.queryByText("비밀 제목")).toBeNull();
  expect(screen.queryByText(/필터 통과/)).toBeNull();
}

it.each(deniedCases)("$name: 조회 차단과 권한 관리", async ({ serve }) => {
  const ctx = await setup(serve);
  await openScope();
  expect(ctx.getSnapshot).toHaveBeenCalled();
  expectReadsHidden();

  fireEvent.click(await enabled("워크플로 허용"));
  await screen.findAllByText(grantSaved);
  await enabled("별칭 저장");
  expectReadsHidden();

  fireEvent.click(await enabled("선택한 메일 본문 허용"));
  await waitFor(() => expect(ctx.permissions()).toHaveLength(2));
  await enabled("별칭 저장");
  expectReadsHidden();

  fireEvent.click(await revokeButton(directMailListRow));
  await screen.findAllByText(grantRevoked);
  expect(ctx.permissions()).toEqual([
    expect.objectContaining({ operation: "mail.list", workflowId: "wf-1", allow: true }),
    expect.objectContaining({ operation: "mail.read", conversationId, allow: true }),
    expect.objectContaining({ operation: "mail.list", conversationId, allow: false }),
  ]);
  await enabled("새로고침");
  await enabled("봇 목록 불러오기");
  await enabled("별칭 저장");
  await enabled("연결 해제 및 재인증");
  expectReadsHidden();
  expect(ctx.reads()).toHaveLength(0);
});

it("snapshot 응답 전에도 관리 화면을 열고, connector_read가 available로 확인된 뒤에만 조회를 보인다", async () => {
  const held = Promise.withResolvers<Snapshot>();
  const ctx = await setup(() => held.promise);
  await openScope();
  expectReadsHidden();
  expect(ctx.reads()).toHaveLength(0);

  await act(async () => {
    held.resolve(availableSnapshot(ctx.base));
  });
  expect(await screen.findByRole("button", { name: "메일 목록 조회" })).toBeTruthy();
  expect(ctx.reads()).toHaveLength(0);
});

it("available일 때만 조회하고, 철회되면 결과를 지우며 다시 켜져도 이전 결과를 보이지 않는다", async () => {
  const ctx = await setup(availableSnapshot);
  await openScope();
  fireEvent.click(await enabled("메일 목록 조회"));
  expect(await screen.findByText(secretSummary)).toBeTruthy();
  expect(ctx.reads()).toHaveLength(1);

  ctx.serveSnapshot(unavailableSnapshot);
  await ctx.refetchSnapshot();
  expectReadsHidden();
  await enabled("봇 목록 불러오기");

  ctx.serveSnapshot(availableSnapshot);
  await ctx.refetchSnapshot();
  await screen.findByRole("button", { name: "메일 목록 조회" });
  expect(screen.queryByText(secretSummary)).toBeNull();
  expect(screen.queryByText("비밀 제목")).toBeNull();
  expect(ctx.reads()).toHaveLength(1);
});

it.each([
  { name: "비공개 대화 메일 조회", button: "메일 목록 조회", secret: secretSummary },
  { name: "워크플로 실행", button: "새로 조회", secret: "조회 3건 · 필터 통과 1건" },
])("$name: 철회 뒤 늦은 응답 차단", async ({ button, secret }) => {
  const ctx = await setup(availableSnapshot, [mailGrant, flowGrant]);
  await openScope();
  const release = ctx.holdReads();
  fireEvent.click(await enabled(button));
  await waitFor(() => expect(ctx.reads()).toHaveLength(1));

  ctx.serveSnapshot(unavailableSnapshot);
  await ctx.refetchSnapshot();
  expectReadsHidden();

  await act(async () => {
    release();
  });
  await enabled("별칭 저장");
  expectReadsHidden();
  expect(screen.queryByText(secret, { exact: false })).toBeNull();

  ctx.serveSnapshot(availableSnapshot);
  await ctx.refetchSnapshot();
  await screen.findByRole("button", { name: button });
  expect(screen.queryByText(secret, { exact: false })).toBeNull();
  expect(ctx.reads()).toHaveLength(1);
});

it.each([
  { name: "비공개 대화 메일 조회", button: "메일 목록 조회", secret: secretSummary },
  { name: "워크플로 실행", button: "새로 조회", secret: "조회 3건 · 필터 통과 1건" },
])(
  "$name: 응답 전 철회 후 재활성화돼도 이전 응답을 표시하지 않는다",
  async ({ button, secret }) => {
    const ctx = await setup(availableSnapshot, [mailGrant, flowGrant]);
    await openScope();
    const release = ctx.holdReads();
    fireEvent.click(await enabled(button));
    await waitFor(() => expect(ctx.reads()).toHaveLength(1));

    ctx.serveSnapshot(unavailableSnapshot);
    await ctx.refetchSnapshot();
    expectReadsHidden();

    ctx.serveSnapshot(availableSnapshot);
    await ctx.refetchSnapshot();
    await screen.findByRole("button", { name: button });

    await act(async () => {
      release();
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    await enabled("별칭 저장");
    await enabled(button);
    expect(screen.queryByText(secret, { exact: false })).toBeNull();
    expect(screen.queryByText(secretSummary)).toBeNull();
    expect(screen.queryByText("비밀 제목")).toBeNull();
    expect(screen.queryByText(/필터 통과/)).toBeNull();
    expect(ctx.reads()).toHaveLength(1);
  },
);

it("허용을 저장하면 최신 snapshot을 다시 읽고 그 결과로만 조회를 연다", async () => {
  const ctx = await setup(availableSnapshot, []);
  await openScope();
  expectReadsHidden();

  const unavailableHeld = Promise.withResolvers<Snapshot>();
  ctx.serveSnapshot(() => unavailableHeld.promise);
  const beforeMailGrant = ctx.getSnapshot.mock.calls.length;
  fireEvent.click(await enabled("메일 목록 허용"));
  await waitFor(() => expect(ctx.permissions()).toHaveLength(1));
  await waitFor(() => expect(ctx.getSnapshot.mock.calls.length).toBeGreaterThan(beforeMailGrant));
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0));
  });
  expectReadsHidden();

  await act(async () => {
    unavailableHeld.resolve(unavailableSnapshot(ctx.base));
  });
  await screen.findAllByText(grantSaved);
  await revokeButton(directMailListRow);
  await enabled("별칭 저장");
  expectReadsHidden();
  const unavailableStatus = screen.getByRole("status").textContent ?? "";
  expect(unavailableStatus).toMatch(grantSaved);
  expect(unavailableStatus).not.toBe("조회 허용을 저장했습니다.");
  const unavailableNotice =
    "조회 허용을 저장했습니다. 개인 데이터 조회는 서버가 허용할 때 사용할 수 있습니다.";
  expect(unavailableStatus).toBe(unavailableNotice);
  expect(ctx.permissions()).toEqual([
    expect.objectContaining({ operation: "mail.list", conversationId, allow: true }),
  ]);

  const availableHeld = Promise.withResolvers<Snapshot>();
  ctx.serveSnapshot(() => availableHeld.promise);
  const beforeFlowGrant = ctx.getSnapshot.mock.calls.length;
  fireEvent.click(await enabled("워크플로 허용"));
  await waitFor(() => expect(ctx.permissions()).toHaveLength(2));
  await waitFor(() => expect(ctx.getSnapshot.mock.calls.length).toBeGreaterThan(beforeFlowGrant));
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0));
  });
  expectReadsHidden();

  await act(async () => {
    availableHeld.resolve(availableSnapshot(ctx.base));
  });
  await screen.findByRole("button", { name: "새로 조회" });
  expect(ctx.getSnapshot.mock.calls.length).toBeGreaterThan(beforeFlowGrant);
  expect(screen.getByRole("button", { name: "메일 목록 조회" })).toBeTruthy();
  expect(await screen.findByText("조회 허용을 저장했습니다.")).toBeTruthy();
  expect(screen.getByRole("status").textContent).toBe("조회 허용을 저장했습니다.");
  expect(screen.queryByText(unavailableNotice)).toBeNull();
  expect(ctx.reads()).toHaveLength(0);
});

it("허용 해제는 표시된 조회 결과를 바로 숨긴다", async () => {
  const ctx = await setup(availableSnapshot);
  await openScope();
  fireEvent.click(await enabled("메일 목록 조회"));
  await screen.findByText(secretSummary);

  fireEvent.click(await revokeButton(directMailListRow));
  expect(screen.queryByText(secretSummary)).toBeNull();
  await screen.findAllByText(grantRevoked);
  expectReadsHidden();
  expect(ctx.permissions().at(-1)).toMatchObject({
    operation: "mail.list",
    conversationId,
    allow: false,
  });
  expect(ctx.reads()).toHaveLength(1);
});

it("서버가 먼저 connector_read를 끄면 화면에 남은 조회 버튼을 눌러도 보호된 POST를 보내지 않는다", async () => {
  const ctx = await setup(availableSnapshot);
  await openScope();
  const read = await enabled("메일 목록 조회");
  expect(ctx.reads()).toHaveLength(0);

  ctx.serveSnapshot(unavailableSnapshot);
  expect(screen.getByRole("button", { name: "메일 목록 조회" })).toBe(read);
  expect(read.hasAttribute("disabled")).toBe(false);

  fireEvent.click(read);
  await waitFor(expectReadsHidden);
  await enabled("별칭 저장");
  expectReadsHidden();
  expect(ctx.reads()).toHaveLength(0);
  expect(ctx.permissions()).toHaveLength(0);
});

it("이전 available snapshot 요청이 늦게 끝나도 서버 비활성화 뒤 조회 클릭 시 POST를 보내지 않고 최신 상태를 유지한다", async () => {
  const ctx = await setup(availableSnapshot);
  await openScope();
  const read = await enabled("메일 목록 조회");
  expect(ctx.reads()).toHaveLength(0);

  const olderSnapshot = Promise.withResolvers<Snapshot>();
  ctx.serveSnapshot(() => olderSnapshot.promise);
  const beforeOlder = ctx.getSnapshot.mock.calls.length;
  const olderRefetch = ctx.startSnapshotRefetch();
  await waitFor(() => expect(ctx.getSnapshot.mock.calls.length).toBe(beforeOlder + 1));

  ctx.serveSnapshot(unavailableSnapshot);
  fireEvent.click(read);
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0));
  });

  await act(async () => {
    olderSnapshot.resolve(availableSnapshot(ctx.base));
    await olderRefetch.catch(() => undefined);
  });

  await waitFor(expectReadsHidden);
  await enabled("별칭 저장");
  expectReadsHidden();
  expect(ctx.disabledSnapshots()).toBeGreaterThan(0);
  expect(ctx.reads()).toHaveLength(0);
  expect(ctx.permissions()).toHaveLength(0);
});

it("사전 확인 통과 뒤 조회 POST에서 connector_read가 503으로 철회되면 조회를 숨기고 계정 관리를 유지한다", async () => {
  const ctx = await setup(availableSnapshot);
  await openScope();
  const read = await enabled("메일 목록 조회");
  expect(ctx.reads()).toHaveLength(0);
  expect(ctx.disabledSnapshots()).toBe(0);

  ctx.revokeAtReadPost();
  fireEvent.click(read);

  await waitFor(() => expect(ctx.reads()).toHaveLength(1));
  await waitFor(() => expect(ctx.disabledSnapshots()).toBeGreaterThan(0));
  await waitFor(expectReadsHidden);
  await enabled("별칭 저장");
  await revokeButton(directMailListRow);
  await enabled("연결 해제 및 재인증");
  expect(screen.getByRole("button", { name: /Gmail #1/ }).getAttribute("aria-pressed")).toBe(
    "true",
  );
  expect(screen.getByText("비서 · 비공개 대화 conv-1")).toBeTruthy();
  expectReadsHidden();
  expect(ctx.reads()).toHaveLength(1);
  expect(ctx.permissions()).toHaveLength(0);
});

it("이전 available 캐시에서 허용 저장 뒤 snapshot이 지연되면 닫힌 상태를 유지하고 새 허용 snapshot으로만 복구된다", async () => {
  const ctx = await setup(availableSnapshot, []);
  await openScope();
  expectReadsHidden();
  const grantButton = await enabled("메일 목록 허용");

  const stalled = Promise.withResolvers<Snapshot>();
  ctx.serveSnapshot(() => stalled.promise);
  const beforeGrant = ctx.getSnapshot.mock.calls.length;

  vi.useFakeTimers();
  try {
    fireEvent.click(grantButton);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(100);
      expect(ctx.permissions()).toHaveLength(1);
      expect(ctx.getSnapshot.mock.calls.length).toBeGreaterThan(beforeGrant);
      await vi.advanceTimersByTimeAsync(5500);
    });
  } finally {
    vi.useRealTimers();
  }

  await screen.findAllByText(grantSaved);
  await revokeButton(directMailListRow);
  await enabled("별칭 저장");
  expectReadsHidden();
  expect(screen.getByRole("status").textContent).toBe(
    "조회 허용을 저장했습니다. 개인 데이터 조회는 서버가 허용할 때 사용할 수 있습니다.",
  );

  await act(async () => {
    stalled.resolve(availableSnapshot(ctx.base));
    await Promise.resolve();
  });
  await enabled("별칭 저장");
  expectReadsHidden();

  ctx.serveSnapshot(unavailableSnapshot);
  await ctx.refetchSnapshot();
  expectReadsHidden();

  ctx.serveSnapshot(availableSnapshot);
  await ctx.refetchSnapshot();
  expect(await screen.findByRole("button", { name: "메일 목록 조회" })).toBeTruthy();
  expect(ctx.reads()).toHaveLength(0);
});

it("조회 결과 표시 뒤 503과 snapshot 지연이 겹쳐도 컨트롤과 결과를 숨기고 늦은 이전 응답에도 복구하지 않는다", async () => {
  const ctx = await setup(availableSnapshot);
  await openScope();
  fireEvent.click(await enabled("메일 목록 조회"));
  expect(await screen.findByText(secretSummary)).toBeTruthy();
  expect(screen.getByText("비밀 제목")).toBeTruthy();
  const read = await enabled("메일 목록 조회");

  const stalled = Promise.withResolvers<Snapshot>();
  ctx.revokeAtReadPost(() => stalled.promise);

  vi.useFakeTimers();
  try {
    fireEvent.click(read);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(100);
      expect(ctx.reads()).toHaveLength(2);
      await vi.advanceTimersByTimeAsync(5500);
    });
  } finally {
    vi.useRealTimers();
  }

  await waitFor(expectReadsHidden);
  await enabled("별칭 저장");
  await revokeButton(directMailListRow);
  await enabled("연결 해제 및 재인증");
  expectReadsHidden();

  await act(async () => {
    stalled.resolve(availableSnapshot(ctx.base));
    await Promise.resolve();
  });
  await enabled("별칭 저장");
  expectReadsHidden();
  expect(ctx.reads()).toHaveLength(2);
});

it("허용 해제는 다른 snapshot 요청이 지연돼도 차단되지 않고 즉시 결과를 숨기고 완료된다", async () => {
  const ctx = await setup(availableSnapshot);
  await openScope();
  fireEvent.click(await enabled("메일 목록 조회"));
  expect(await screen.findByText(secretSummary)).toBeTruthy();
  const revoke = await revokeButton(directMailListRow);

  const stalled = Promise.withResolvers<Snapshot>();
  ctx.serveSnapshot(() => stalled.promise);
  const beforeStall = ctx.getSnapshot.mock.calls.length;
  const inFlight = ctx.startSnapshotRefetch();
  await waitFor(() => expect(ctx.getSnapshot.mock.calls.length).toBe(beforeStall + 1));

  vi.useFakeTimers();
  try {
    fireEvent.click(revoke);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(50);
    });
    expectReadsHidden();
    expect(screen.getByRole("status").textContent).toBe("조회 허용을 해제했습니다.");
    expect(ctx.permissions().at(-1)).toMatchObject({
      operation: "mail.list",
      conversationId,
      allow: false,
    });
  } finally {
    vi.useRealTimers();
  }

  await enabled("별칭 저장");
  expectReadsHidden();
  await act(async () => {
    stalled.resolve(availableSnapshot(ctx.base));
    await inFlight.catch(() => undefined);
  });
  expectReadsHidden();
  expect(ctx.reads()).toHaveLength(1);
});

it("snapshot 지연 시간 초과 뒤 화면을 이탈했다가 같은 캐시로 다시 마운트해도 검증된 응답 전까지 조회를 열지 않는다", async () => {
  const ctx = await setup(availableSnapshot, []);
  await openScope();
  expectReadsHidden();
  const grantButton = await enabled("메일 목록 허용");

  const stalled = Promise.withResolvers<Snapshot>();
  ctx.serveSnapshot(() => stalled.promise);
  const beforeGrant = ctx.getSnapshot.mock.calls.length;

  vi.useFakeTimers();
  try {
    fireEvent.click(grantButton);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(100);
      expect(ctx.permissions()).toHaveLength(1);
      expect(ctx.getSnapshot.mock.calls.length).toBeGreaterThan(beforeGrant);
      await vi.advanceTimersByTimeAsync(5500);
    });
  } finally {
    vi.useRealTimers();
  }

  await screen.findAllByText(grantSaved);
  await revokeButton(directMailListRow);
  await enabled("별칭 저장");
  expectReadsHidden();
  expect(screen.getByRole("status").textContent).toBe(
    "조회 허용을 저장했습니다. 개인 데이터 조회는 서버가 허용할 때 사용할 수 있습니다.",
  );

  const pendingFresh = Promise.withResolvers<Snapshot>();
  ctx.serveSnapshot(() => pendingFresh.promise);

  ctx.unmountManager();
  expect(screen.queryByTestId("personal-manager")).toBeNull();
  ctx.mountManager();
  expect(screen.getByTestId("personal-manager")).toBeTruthy();

  await openScope();
  await enabled("새로고침");
  await enabled("봇 목록 불러오기");
  await enabled("별칭 저장");
  await enabled("워크플로 허용");
  await revokeButton(directMailListRow);
  await enabled("연결 해제 및 재인증");
  expect(screen.getByRole("button", { name: /Gmail #1/ }).getAttribute("aria-pressed")).toBe(
    "true",
  );
  expectReadsHidden();
  expect(ctx.reads()).toHaveLength(0);

  await act(async () => {
    stalled.resolve(availableSnapshot(ctx.base));
    await Promise.resolve();
  });
  await enabled("별칭 저장");
  await revokeButton(directMailListRow);
  expectReadsHidden();
  expect(ctx.reads()).toHaveLength(0);

  ctx.serveSnapshot(unavailableSnapshot);
  await act(async () => {
    pendingFresh.resolve(unavailableSnapshot(ctx.base));
    await Promise.resolve();
  });
  await ctx.refetchSnapshot();
  await enabled("별칭 저장");
  await revokeButton(directMailListRow);
  await enabled("연결 해제 및 재인증");
  expectReadsHidden();
  expect(ctx.disabledSnapshots()).toBeGreaterThan(0);
  expect(ctx.reads()).toHaveLength(0);

  ctx.serveSnapshot(availableSnapshot);
  await ctx.refetchSnapshot();
  await enabled("메일 목록 조회");
  expect(screen.getByLabelText("받은편지함 검색어")).toBeTruthy();
  expect(screen.queryByText(secretSummary)).toBeNull();
  expect(screen.queryByText("비밀 제목")).toBeNull();
  expect(ctx.reads()).toHaveLength(0);
});
