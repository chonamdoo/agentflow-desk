import { type Artifact, ArtifactHtmlPreviewSchema, type ItemOf } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  fetchArtifactHtmlPreview,
  groupHtmlArtifactsByItem,
  isAttributedHtmlTurnArtifact,
} from "@/components/thread/session-html-artifacts";
import { Transcript } from "@/components/thread/transcript";
import { listSessionArtifacts, sessionArtifactsKey } from "@/components/workbench/overview-api";
import { ClientProvider } from "@/lib/api";
import { createHttpClient } from "@/lib/api/http-client";
import type { TranscriptState } from "@/lib/transcript/reducer";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";

const SHA = "a".repeat(64);
const ART_1 = `tres-${"1".repeat(64)}`;
const ART_2 = `tres-${"2".repeat(64)}`;
const ART_OTHER_SESSION = `tres-${"3".repeat(64)}`;
const ART_OTHER_THREAD = `tres-${"4".repeat(64)}`;

const RAW_HTML =
  '<section><h2>검색 결과</h2><p>안전 본문</p><script>alert(1)</script><img src="https://evil.example/x.png"></section>';

const PREVIEW_PAYLOAD = (artifactId: string, sessionId: string, itemId: string, title: string) => ({
  artifactId,
  sessionId,
  itemId,
  title,
  rawSource: RAW_HTML,
  htmlPreview: {
    schema: "afdesk.html-preview/1" as const,
    supported: true,
    strippedCount: 2,
    truncated: false,
    nodes: [
      { kind: "heading" as const, level: 2, text: "검색 결과" },
      { kind: "paragraph" as const, text: "안전 본문" },
    ],
  },
});

function makeArtifact(overrides: Partial<Artifact> = {}): Artifact {
  return {
    id: ART_1,
    kind: "file",
    name: "summary.html",
    mediaType: "text/html",
    path: "artifacts/s1/results/summary.html",
    sizeBytes: RAW_HTML.length,
    sha256: SHA,
    projectId: "p1",
    sessionId: "s1",
    threadId: "t1",
    itemId: "m1",
    createdAt: "2026-12-29T10:00:00.000Z",
    ...overrides,
  };
}

function makeTranscript(
  sessionId: string,
  threadId: string,
  items: ItemOf<"assistant_message">[],
): TranscriptState {
  const byId: TranscriptState["items"] = {};
  const itemIds: string[] = [];
  const turnIds: string[] = [];
  const turns: TranscriptState["turns"] = {};
  items.forEach((item, index) => {
    const turnId = `turn-${index + 1}`;
    byId[item.id] = {
      item,
      threadId,
      turnId,
      position: index + 1,
      createdAt: `2026-12-29T10:0${index}:00.000Z`,
    };
    itemIds.push(item.id);
    turnIds.push(turnId);
    turns[turnId] = {
      id: turnId,
      threadId,
      status: "completed",
      startedAt: `2026-12-29T10:0${index}:00.000Z`,
      completedAt: `2026-12-29T10:0${index}:01.000Z`,
      error: null,
    };
  });
  return {
    sessionId,
    seq: items.length,
    rootThreadId: threadId,
    threads: {
      [threadId]: {
        id: threadId,
        parentThreadId: null,
        parentItemId: null,
        title: null,
        agentType: null,
        itemIds,
        turnIds,
      },
    },
    turns,
    items: byId,
    usage: null,
    title: null,
    model: null,
    earlierTurns: 0,
  };
}

function jsonRes(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json", "cache-control": "no-store" },
  });
}

const initialConn = useConnectionStore.getState();
const initialLang = useLocaleStore.getState().language;
const originalClientHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");
const originalOffsetHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetHeight");

beforeEach(() => {
  Object.defineProperty(HTMLElement.prototype, "clientHeight", {
    configurable: true,
    get() {
      return 800;
    },
  });
  Object.defineProperty(HTMLElement.prototype, "offsetHeight", {
    configurable: true,
    get() {
      return 120;
    },
  });
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue({
    x: 0,
    y: 0,
    top: 0,
    left: 0,
    right: 680,
    bottom: 800,
    width: 680,
    height: 800,
    toJSON: () => ({}),
  } as DOMRect);
  useLocaleStore.setState({ language: "ko" });
  useConnectionStore.setState({
    auth: "ok",
    hostInstanceId: "host-a",
    accountScope: "acct-a",
    draftScope: null,
    checkingDrafts: false,
  });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  if (originalClientHeight) {
    Object.defineProperty(HTMLElement.prototype, "clientHeight", originalClientHeight);
  }
  if (originalOffsetHeight) {
    Object.defineProperty(HTMLElement.prototype, "offsetHeight", originalOffsetHeight);
  }
  useLocaleStore.setState({ language: initialLang });
  useConnectionStore.setState({
    auth: initialConn.auth,
    hostInstanceId: initialConn.hostInstanceId,
    accountScope: initialConn.accountScope,
    draftScope: initialConn.draftScope,
    checkingDrafts: initialConn.checkingDrafts,
  });
});

describe("session HTML result attribution and preview cards", () => {
  it("accepts only tres- text/html file turn results matching session/thread/item and sha256", () => {
    expect(isAttributedHtmlTurnArtifact(makeArtifact(), "s1", "t1")).toBe(true);
    expect(
      isAttributedHtmlTurnArtifact(
        makeArtifact({ mediaType: "text/html; charset=utf-8" }),
        "s1",
        "t1",
      ),
    ).toBe(true);
    expect(isAttributedHtmlTurnArtifact(makeArtifact({ id: "att-forged-html" }), "s1", "t1")).toBe(
      false,
    );
    expect(isAttributedHtmlTurnArtifact(makeArtifact({ kind: "image" }), "s1", "t1")).toBe(false);
    expect(
      isAttributedHtmlTurnArtifact(makeArtifact({ mediaType: "text/markdown" }), "s1", "t1"),
    ).toBe(false);
    expect(isAttributedHtmlTurnArtifact(makeArtifact({ sha256: null }), "s1", "t1")).toBe(false);
    expect(isAttributedHtmlTurnArtifact(makeArtifact({ sessionId: "s2" }), "s1", "t1")).toBe(false);
    expect(isAttributedHtmlTurnArtifact(makeArtifact({ threadId: "t2" }), "s1", "t1")).toBe(false);
    expect(isAttributedHtmlTurnArtifact(makeArtifact({ itemId: null }), "s1", "t1")).toBe(false);

    const grouped = groupHtmlArtifactsByItem(
      [
        makeArtifact(),
        makeArtifact({ id: ART_OTHER_SESSION, sessionId: "s2" }),
        makeArtifact({ id: ART_OTHER_THREAD, threadId: "t2" }),
        makeArtifact({ id: "att-raw-html" }),
      ],
      "s1",
      "t1",
    );
    expect(grouped.size).toBe(1);
    expect(grouped.get("m1")?.map((a) => a.id)).toEqual([ART_1]);
  });

  it("parses strict ArtifactHtmlPreviewSchema and rejects mismatched identity or unknown schema", async () => {
    const valid = PREVIEW_PAYLOAD(ART_1, "s1", "m1", "summary.html");
    expect(ArtifactHtmlPreviewSchema.safeParse(valid).success).toBe(true);
    expect(ArtifactHtmlPreviewSchema.safeParse({ ...valid, extra: true }).success).toBe(false);
    expect(
      ArtifactHtmlPreviewSchema.safeParse({
        ...valid,
        htmlPreview: { ...valid.htmlPreview, schema: "afdesk.inline-report/1" },
      }).success,
    ).toBe(false);

    const fetchMock = vi.fn(async (input: string | URL | Request, init?: RequestInit) => {
      expect(String(input)).toContain(
        `/api/artifacts/${ART_1}?view=html-preview&sessionId=s1&itemId=m1`,
      );
      expect(init?.cache).toBe("no-store");
      expect(init?.credentials).toBe("include");
      return jsonRes(PREVIEW_PAYLOAD(ART_2, "s1", "m1", "summary.html"));
    });
    vi.stubGlobal("fetch", fetchMock);
    await expect(
      fetchArtifactHtmlPreview(ART_1, "s1", "m1", "http://127.0.0.1:4318"),
    ).rejects.toThrow("html_preview_identity_mismatch");
  });

  it("fetches /api/artifacts list once across messages, renders HtmlResultCard, ignores markdown IDs, and expands/closes", async () => {
    const listCalls: string[] = [];
    const previewCalls: string[] = [];
    const artifacts = [
      makeArtifact({ id: ART_1, itemId: "m1", name: "one.html" }),
      makeArtifact({ id: ART_2, itemId: "m2", name: "two.html" }),
      makeArtifact({ id: "att-model-mentioned", itemId: "m1", name: "forged.html" }),
      makeArtifact({
        id: `tres-${"5".repeat(64)}`,
        itemId: "m1",
        name: "note.md",
        mediaType: "text/markdown",
      }),
    ];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string | URL | Request, init?: RequestInit) => {
        const url = String(input);
        if (url.includes("/api/artifacts?")) {
          listCalls.push(url);
          return jsonRes(artifacts);
        }
        if (url.includes("view=html-preview")) {
          previewCalls.push(url);
          expect(init?.cache).toBe("no-store");
          if (url.includes(ART_1)) {
            return jsonRes(PREVIEW_PAYLOAD(ART_1, "s1", "m1", "one.html"));
          }
          if (url.includes(ART_2)) {
            return jsonRes(PREVIEW_PAYLOAD(ART_2, "s1", "m2", "two.html"));
          }
        }
        return jsonRes({ error: { code: "not_found", message: "unexpected" } }, 404);
      }),
    );

    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const client = createHttpClient("http://127.0.0.1:4318");
    const transcript = makeTranscript("s1", "t1", [
      {
        id: "m1",
        kind: "assistant_message",
        status: "completed",
        text: `참고: att-model-mentioned https://evil.example/page.html`,
      },
      {
        id: "m2",
        kind: "assistant_message",
        status: "completed",
        text: "두 번째 결과",
      },
    ]);

    const { container } = render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <Transcript transcript={transcript} sessionId="s1" threadId="t1" />
        </ClientProvider>
      </QueryClientProvider>,
    );

    await waitFor(() => {
      expect(screen.getAllByTestId("html-result-card").length).toBe(2);
    });
    expect(listCalls).toHaveLength(1);
    expect(previewCalls).toHaveLength(2);
    expect(container.querySelector("script")).toBeNull();
    expect(container.querySelector("iframe")).toBeNull();
    expect(container.querySelector("img")).toBeNull();

    const expandBtns = screen.getAllByTestId("html-result-expand-btn");
    const firstExpandBtn = expandBtns[0];
    if (!firstExpandBtn) throw new Error("missing expand button");
    fireEvent.click(firstExpandBtn);
    expect(screen.getByTestId("html-result-dialog")).toBeTruthy();

    fireEvent.keyDown(screen.getByTestId("html-result-dialog"), { key: "Escape" });
    expect(screen.queryByTestId("html-result-dialog")).toBeNull();
    expect(document.activeElement).toBe(firstExpandBtn);
  });

  it("removes cards and expanded dialog on host, session, auth loss, or preview error without leaking rawSource", async () => {
    let previewStatus = 200;
    const artifacts = [makeArtifact({ id: ART_1, itemId: "m1", name: "one.html" })];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string | URL | Request) => {
        const url = String(input);
        if (url.includes("/api/artifacts?")) {
          return jsonRes(url.includes("sessionId=s1") ? artifacts : []);
        }
        if (url.includes("view=html-preview")) {
          if (previewStatus !== 200) {
            return jsonRes(
              { error: { code: "forbidden", message: "denied" }, rawSource: RAW_HTML },
              previewStatus,
            );
          }
          return jsonRes(PREVIEW_PAYLOAD(ART_1, "s1", "m1", "one.html"));
        }
        return jsonRes({}, 404);
      }),
    );

    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const client = createHttpClient("http://127.0.0.1:4318");
    const transcriptS1 = makeTranscript("s1", "t1", [
      { id: "m1", kind: "assistant_message", status: "completed", text: "첫 결과" },
    ]);
    const transcriptS2 = makeTranscript("s2", "t2", [
      { id: "m1", kind: "assistant_message", status: "completed", text: "다른 세션" },
    ]);

    const { rerender } = render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <Transcript transcript={transcriptS1} sessionId="s1" threadId="t1" />
        </ClientProvider>
      </QueryClientProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId("html-result-card")).toBeTruthy();
    });
    fireEvent.click(screen.getByTestId("html-result-expand-btn"));
    expect(screen.getByTestId("html-result-dialog")).toBeTruthy();

    act(() => {
      useConnectionStore.setState({ hostInstanceId: "host-b" });
    });
    await waitFor(() => {
      expect(screen.queryByTestId("html-result-dialog")).toBeNull();
    });

    await waitFor(() => {
      expect(screen.getByTestId("html-result-card")).toBeTruthy();
    });
    fireEvent.click(screen.getByTestId("html-result-expand-btn"));
    expect(screen.getByTestId("html-result-dialog")).toBeTruthy();

    act(() => {
      useConnectionStore.setState({ auth: "unauthorized" });
    });
    expect(screen.queryByTestId("html-result-dialog")).toBeNull();
    expect(screen.queryByTestId("html-result-card")).toBeNull();
    expect(document.body.textContent).not.toContain("<script>alert(1)</script>");

    previewStatus = 403;
    act(() => {
      useConnectionStore.setState({ auth: "ok" });
    });
    await waitFor(() => {
      expect(screen.getByTestId("session-html-artifact-error")).toBeTruthy();
    });
    expect(screen.queryByTestId("html-result-card")).toBeNull();
    expect(document.body.textContent).not.toContain("<script>alert(1)</script>");

    previewStatus = 200;
    rerender(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <Transcript transcript={transcriptS2} sessionId="s2" threadId="t2" />
        </ClientProvider>
      </QueryClientProvider>,
    );
    await waitFor(() => {
      expect(screen.queryByTestId("session-html-artifact-error")).toBeNull();
      expect(screen.queryByTestId("html-result-card")).toBeNull();
    });

    await act(async () => {
      await queryClient.invalidateQueries({ queryKey: sessionArtifactsKey("s2") });
    });
    expect(screen.queryByTestId("html-result-card")).toBeNull();
  });

  it("refreshes when artifact.created invalidates sessionArtifactsKey", async () => {
    let listItems: Artifact[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string | URL | Request) => {
        const url = String(input);
        if (url.includes("/api/artifacts?")) return jsonRes(listItems);
        if (url.includes("view=html-preview")) {
          return jsonRes(PREVIEW_PAYLOAD(ART_1, "s1", "m1", "live.html"));
        }
        return jsonRes({}, 404);
      }),
    );

    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const client = createHttpClient("http://127.0.0.1:4318");
    const transcript = makeTranscript("s1", "t1", [
      { id: "m1", kind: "assistant_message", status: "completed", text: "완료" },
    ]);

    render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <Transcript transcript={transcript} sessionId="s1" threadId="t1" />
        </ClientProvider>
      </QueryClientProvider>,
    );

    await waitFor(() => {
      expect(screen.queryByTestId("html-result-card")).toBeNull();
    });

    listItems = [makeArtifact({ id: ART_1, itemId: "m1", name: "live.html" })];
    await act(async () => {
      await queryClient.invalidateQueries({ queryKey: sessionArtifactsKey("s1") });
    });

    await waitFor(() => {
      expect(screen.getByTestId("html-result-card")).toBeTruthy();
      expect(screen.getByText("live.html")).toBeTruthy();
    });
  });

  it("renders HTML result card for cancelled empty assistant_message items", async () => {
    const artifacts = [
      makeArtifact({ id: ART_1, itemId: "interrupted-files:turn-1", name: "partial.html" }),
    ];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string | URL | Request) => {
        const url = String(input);
        if (url.includes("/api/artifacts?")) return jsonRes(artifacts);
        if (url.includes("view=html-preview")) {
          return jsonRes(PREVIEW_PAYLOAD(ART_1, "s1", "interrupted-files:turn-1", "partial.html"));
        }
        return jsonRes({}, 404);
      }),
    );

    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const client = createHttpClient("http://127.0.0.1:4318");
    const transcript = makeTranscript("s1", "t1", [
      {
        id: "interrupted-files:turn-1",
        kind: "assistant_message",
        status: "cancelled",
        text: "",
      },
    ]);

    render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <Transcript transcript={transcript} sessionId="s1" threadId="t1" />
        </ClientProvider>
      </QueryClientProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId("html-result-card")).toBeTruthy();
      expect(screen.getByText("partial.html")).toBeTruthy();
    });
  });

  it("keeps expanded card and raw view during reconnect draft check, then clears on hostEnvironmentId change", async () => {
    const artifacts = [makeArtifact({ id: ART_1, itemId: "m1", name: "one.html" })];
    const fetchMock = vi.fn(async (input: string | URL | Request) => {
      const url = String(input);
      if (url.includes("/api/artifacts?")) return jsonRes(artifacts);
      if (url.includes("view=html-preview")) {
        return jsonRes(PREVIEW_PAYLOAD(ART_1, "s1", "m1", "one.html"));
      }
      return jsonRes({}, 404);
    });
    vi.stubGlobal("fetch", fetchMock);

    act(() => {
      useConnectionStore.setState({
        auth: "ok",
        hostInstanceId: "host-a",
        checkingDrafts: false,
        draftScope: {
          origin: "http://127.0.0.1:4318",
          hostEnvironmentId: "env-a",
          accountScope: "acct-a",
          deviceId: "dev-a",
        },
      });
    });

    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const client = createHttpClient("http://127.0.0.1:4318");
    const transcript = makeTranscript("s1", "t1", [
      { id: "m1", kind: "assistant_message", status: "completed", text: "첫 결과" },
    ]);

    render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <Transcript transcript={transcript} sessionId="s1" threadId="t1" />
        </ClientProvider>
      </QueryClientProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId("html-result-card")).toBeTruthy();
    });
    fireEvent.click(screen.getByTestId("html-result-mode-raw"));
    fireEvent.click(screen.getByTestId("html-result-expand-btn"));
    expect(screen.getByTestId("html-result-dialog")).toBeTruthy();
    expect(screen.getByTestId("html-result-raw-expanded")).toBeTruthy();

    act(() => {
      useConnectionStore.setState({ draftScope: null, checkingDrafts: true });
    });
    expect(screen.getByTestId("html-result-dialog")).toBeTruthy();
    expect(screen.getByTestId("html-result-raw-expanded")).toBeTruthy();

    act(() => {
      useConnectionStore.setState({
        checkingDrafts: false,
        draftScope: {
          origin: "http://127.0.0.1:4318",
          hostEnvironmentId: "env-a",
          accountScope: "acct-a",
          deviceId: "dev-a",
        },
      });
    });
    expect(screen.getByTestId("html-result-dialog")).toBeTruthy();
    expect(screen.getByTestId("html-result-raw-expanded")).toBeTruthy();

    act(() => {
      useConnectionStore.setState({
        draftScope: {
          origin: "http://127.0.0.1:4318",
          hostEnvironmentId: "env-b",
          accountScope: "acct-a",
          deviceId: "dev-a",
        },
      });
    });
    await waitFor(() => {
      expect(screen.queryByTestId("html-result-dialog")).toBeNull();
    });
  });

  it("ignores late 401 from aborted listSessionArtifacts and uses no-store", async () => {
    const controller = new AbortController();
    const fetchMock = vi.fn(async (_input: string | URL | Request, init?: RequestInit) => {
      expect(init?.cache).toBe("no-store");
      expect(init?.signal).toBe(controller.signal);
      controller.abort();
      return jsonRes({ error: { code: "unauthorized", message: "expired" } }, 401);
    });
    vi.stubGlobal("fetch", fetchMock);

    await expect(
      listSessionArtifacts("s1", "http://127.0.0.1:4318", controller.signal),
    ).rejects.toThrow();
    expect(useConnectionStore.getState().auth).toBe("ok");
  });

  it("shows a dedicated message for 413 preview_too_large without leaking rawSource", async () => {
    const artifacts = [makeArtifact({ id: ART_1, itemId: "m1", name: "huge.html" })];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string | URL | Request) => {
        const url = String(input);
        if (url.includes("/api/artifacts?")) return jsonRes(artifacts);
        if (url.includes("view=html-preview")) {
          return jsonRes(
            { error: { code: "preview_too_large", message: "too large" }, rawSource: RAW_HTML },
            413,
          );
        }
        return jsonRes({}, 404);
      }),
    );

    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const client = createHttpClient("http://127.0.0.1:4318");
    const transcript = makeTranscript("s1", "t1", [
      { id: "m1", kind: "assistant_message", status: "completed", text: "큰 파일" },
    ]);

    render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <Transcript transcript={transcript} sessionId="s1" threadId="t1" />
        </ClientProvider>
      </QueryClientProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId("session-html-artifact-error").textContent).toBe(
        "파일이 커서 미리 볼 수 없어요. 결과 탭에서 원문을 받으세요.",
      );
    });
    expect(screen.queryByTestId("html-result-card")).toBeNull();
    expect(document.body.textContent).not.toContain("<script>alert(1)</script>");
  });
});
