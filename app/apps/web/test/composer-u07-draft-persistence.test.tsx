import { QueryClient } from "@tanstack/react-query";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SessionComposer } from "@/components/composer/composer";
import { ComposerBox } from "@/components/composer/composer-box";
import { NetworkSettings } from "@/components/settings/sections-network";
import type { CodeDenClient } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { httpAuthApi, httpNetworkApi } from "@/lib/api/network-api";
import { startRealtime } from "@/lib/realtime";
import {
  COMPOSER_SCOPED_DRAFT_STORAGE_KEY,
  type ComposerAttachment,
  getDraft,
  MAX_PERSISTED_ATTACHMENT_BYTES,
  MAX_PERSISTED_ATTACHMENTS_PER_DRAFT,
  newSessionDraftKey,
  purgePersistedComposerDrafts,
  useComposerStore,
} from "@/stores/composer";
import {
  getComposerDraftAuthEpoch,
  readScopedComposerDrafts,
} from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

const LEGACY_LOCAL_KEY = "codeden.composer";

function makeFileAttachment(id: string, name: string, payload = "hello-u07"): ComposerAttachment {
  return {
    id,
    type: "file",
    name,
    path: name,
    mediaType: "text/plain",
    data: btoa(payload),
  };
}

beforeEach(() => {
  sessionStorage.clear();
  localStorage.clear();
  useConnectionStore.setState({
    auth: "ok",
    socket: "open",
    disconnected: false,
    hostInstanceId: "host-alpha",
    hostEnvironmentId: null,
    accountScope: "acct-alpha",
  });
  useComposerStore.setState({ drafts: {}, storageWarning: null });
});

afterEach(() => {
  vi.restoreAllMocks();
  sessionStorage.clear();
  localStorage.clear();
  useComposerStore.setState({ drafts: {}, storageWarning: null });
});

describe("Unified #1080 + #1158 U07 pre-send drafts, attachments, mentions, and isolation", () => {
  it("uses a single unified sessionStorage key with zero duplicate layers for new and existing sessions", async () => {
    const newKey = newSessionDraftKey("proj-1");
    const sessionKey = "sess-existing-1";
    const newAtt = makeFileAttachment("att-new", "new-spec.txt", "new-payload");
    const sessAtt = makeFileAttachment("att-sess", "session-log.txt", "session-payload");

    useComposerStore.getState().setText(newKey, "@README.md check new session");
    useComposerStore.getState().addAttachments(newKey, [newAtt]);
    useComposerStore.getState().setText(sessionKey, "@package.json follow up existing session");
    useComposerStore.getState().addAttachments(sessionKey, [sessAtt]);

    expect(COMPOSER_SCOPED_DRAFT_STORAGE_KEY).toBe("agentflow.session-drafts");
    expect(sessionStorage.length).toBe(1);
    expect(sessionStorage.key(0)).toBe("agentflow.session-drafts");
    expect(localStorage.getItem(LEGACY_LOCAL_KEY)).toBeNull();

    useComposerStore.setState({ drafts: {} });
    await useComposerStore.persist.rehydrate();
    expect(getDraft(useComposerStore.getState(), newKey)).toEqual({
      text: "@README.md check new session",
      attachments: [newAtt],
    });
    expect(getDraft(useComposerStore.getState(), sessionKey)).toEqual({
      text: "@package.json follow up existing session",
      attachments: [sessAtt],
    });

    useComposerStore.getState().clear(newKey);
    const afterClearNew = readScopedComposerDrafts();
    expect(afterClearNew[newKey]).toBeUndefined();
    expect(afterClearNew[sessionKey]).toEqual({
      text: "@package.json follow up existing session",
      attachments: [sessAtt],
    });

    useComposerStore.getState().clear(sessionKey);
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
  });

  it("preserves #1080 blocked-storage SecurityError fallback and non-object JSON array rejection", async () => {
    sessionStorage.setItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY, '["not-a-record"]');
    useComposerStore.setState({ drafts: {} });
    await useComposerStore.persist.rehydrate();
    expect(useComposerStore.getState().drafts).toEqual({});
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();

    const originalDescriptor = Object.getOwnPropertyDescriptor(globalThis, "sessionStorage");
    Object.defineProperty(globalThis, "sessionStorage", {
      configurable: true,
      get() {
        throw new DOMException("The operation is insecure.", "SecurityError");
      },
    });
    try {
      const att = makeFileAttachment("att-sec", "sec.txt", "sec");
      expect(() => {
        useComposerStore.getState().setText("sess-restricted", "@README.md in-memory only");
        useComposerStore.getState().addAttachments("sess-restricted", [att]);
      }).not.toThrow();
      expect(getDraft(useComposerStore.getState(), "sess-restricted")).toEqual({
        text: "@README.md in-memory only",
        attachments: [att],
      });
      await expect(useComposerStore.persist.rehydrate()).resolves.toBeUndefined();
      expect(() => useComposerStore.getState().clear("sess-restricted")).not.toThrow();
      expect(getDraft(useComposerStore.getState(), "sess-restricted")).toEqual({
        text: "",
        attachments: [],
      });
    } finally {
      if (originalDescriptor) {
        Object.defineProperty(globalThis, "sessionStorage", originalDescriptor);
      }
    }
  });

  it("purges scoped drafts immediately on 401 unauthorized, sign-out, account switch, and host switch with 0 leakage", async () => {
    const newKey = newSessionDraftKey("proj-iso");
    const sessionKey = "sess-iso-1";
    const att = makeFileAttachment("att-secret", "secret.txt", "confidential");

    useComposerStore.getState().setText(newKey, "@secret.md private new");
    useComposerStore.getState().addAttachments(newKey, [att]);
    useComposerStore.getState().setText(sessionKey, "@secret.md private session");
    useComposerStore.getState().addAttachments(sessionKey, [att]);
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).not.toBeNull();

    localStorage.setItem(
      LEGACY_LOCAL_KEY,
      JSON.stringify({ state: { drafts: { [newKey]: { text: "legacy-leak", attachments: [] } } } }),
    );
    const epochBefore401 = getComposerDraftAuthEpoch();
    useConnectionStore.getState().setAuth("unauthorized");
    expect(getComposerDraftAuthEpoch()).toBeGreaterThan(epochBefore401);
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
    expect(localStorage.getItem(LEGACY_LOCAL_KEY)).toBeNull();
    expect(getDraft(useComposerStore.getState(), newKey)).toEqual({ text: "", attachments: [] });
    expect(getDraft(useComposerStore.getState(), sessionKey)).toEqual({
      text: "",
      attachments: [],
    });
    await useComposerStore.persist.rehydrate();
    expect(getDraft(useComposerStore.getState(), newKey)).toEqual({ text: "", attachments: [] });
    expect(getDraft(useComposerStore.getState(), sessionKey)).toEqual({
      text: "",
      attachments: [],
    });

    useConnectionStore.setState({
      auth: "ok",
      hostInstanceId: "host-alpha",
      accountScope: "acct-alpha",
    });
    useComposerStore.getState().setText(newKey, "@doc.md new acct-alpha");
    useComposerStore.getState().addAttachments(newKey, [att]);
    useComposerStore.getState().setText(sessionKey, "@doc.md acct-alpha");
    useComposerStore.getState().addAttachments(sessionKey, [att]);
    expect(readScopedComposerDrafts()[sessionKey]?.attachments).toHaveLength(1);
    expect(readScopedComposerDrafts()[newKey]?.text).toBe("@doc.md new acct-alpha");

    useConnectionStore.getState().setAccountScope("acct-beta");
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
    expect(localStorage.getItem(LEGACY_LOCAL_KEY)).toBeNull();
    expect(readScopedComposerDrafts()).toEqual({});
    expect(getDraft(useComposerStore.getState(), newKey)).toEqual({ text: "", attachments: [] });
    expect(getDraft(useComposerStore.getState(), sessionKey)).toEqual({
      text: "",
      attachments: [],
    });

    useComposerStore.getState().setText(newKey, "@doc.md new host-alpha");
    useComposerStore.getState().addAttachments(newKey, [att]);
    useComposerStore.getState().setText(sessionKey, "@doc.md host-alpha");
    useComposerStore.getState().addAttachments(sessionKey, [att]);
    useConnectionStore.getState().setHostMode("normal", "host-beta");
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
    expect(localStorage.getItem(LEGACY_LOCAL_KEY)).toBeNull();
    expect(readScopedComposerDrafts()).toEqual({});
    expect(getDraft(useComposerStore.getState(), newKey)).toEqual({ text: "", attachments: [] });
    expect(getDraft(useComposerStore.getState(), sessionKey)).toEqual({
      text: "",
      attachments: [],
    });

    useComposerStore.getState().setText(newKey, "@doc.md before signout");
    useComposerStore.getState().addAttachments(newKey, [att]);
    vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response(null, { status: 204 }));
    await httpAuthApi("http://localhost:4317").signOut();
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
    expect(localStorage.getItem(LEGACY_LOCAL_KEY)).toBeNull();
    expect(getDraft(useComposerStore.getState(), newKey)).toEqual({ text: "", attachments: [] });

    useComposerStore.getState().setText(newKey, "@doc.md before signout-all");
    useComposerStore.getState().addAttachments(newKey, [att]);
    const fakeFetcher = {
      get: vi.fn(),
      post: vi.fn(),
      call: vi.fn(
        async (_method: string, _path: string, _body: unknown, parse: (v: unknown) => unknown) =>
          parse({ ok: true }),
      ),
      raw: vi.fn(),
    };
    const netApi = httpNetworkApi(fakeFetcher as unknown as Parameters<typeof httpNetworkApi>[0]);
    await netApi.signOutAll();
    expect(getDraft(useComposerStore.getState(), newKey)).toEqual({
      text: "@doc.md before signout-all",
      attachments: [att],
    });
    await netApi.signOutAll({ includesCurrent: true });
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
    expect(localStorage.getItem(LEGACY_LOCAL_KEY)).toBeNull();
    expect(getDraft(useComposerStore.getState(), newKey)).toEqual({ text: "", attachments: [] });
  });

  it("rejects mismatched host or account envelope during F5 hydration", () => {
    sessionStorage.setItem(
      COMPOSER_SCOPED_DRAFT_STORAGE_KEY,
      JSON.stringify({
        v: 1,
        origin: window.location.origin,
        hostInstanceId: "host-other",
        accountScope: "acct-alpha",
        epoch: 1,
        drafts: {
          "sess-foreign": {
            text: "leaked",
            attachments: [makeFileAttachment("a-foreign", "foreign.txt")],
          },
        },
      }),
    );

    expect(readScopedComposerDrafts()).toEqual({});
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
  });

  it("prevents data loss and warns clearly on QuotaExceededError and attachment cap overflow", () => {
    const newKey = newSessionDraftKey("proj-quota");
    const smallAtt = makeFileAttachment("att-small", "small.txt", "keep-me");
    const quotaErr = new DOMException("Storage quota exceeded", "QuotaExceededError");
    const setItemSpy = vi.spyOn(Storage.prototype, "setItem").mockImplementation((k: string) => {
      if (k === COMPOSER_SCOPED_DRAFT_STORAGE_KEY) throw quotaErr;
    });

    useComposerStore.getState().setText(newKey, "@README.md must not be lost");
    useComposerStore.getState().addAttachments(newKey, [smallAtt]);

    expect(useComposerStore.getState().storageWarning).toBe("quota_exceeded");
    expect(getDraft(useComposerStore.getState(), newKey)).toEqual({
      text: "@README.md must not be lost",
      attachments: [smallAtt],
    });

    renderWithClient(
      <ComposerBox draftKey={newKey} placeholder="Ask" onKeyDown={() => {}}>
        <span />
      </ComposerBox>,
    );
    const warning = screen.getByTestId("composer-draft-storage-warning");
    expect(warning.getAttribute("data-warning-kind")).toBe("quota_exceeded");

    setItemSpy.mockRestore();
    purgePersistedComposerDrafts();

    const oversizedData = "A".repeat(Math.ceil(((MAX_PERSISTED_ATTACHMENT_BYTES + 1024) * 4) / 3));
    const oversizedAtt: ComposerAttachment = {
      id: "att-huge",
      type: "file",
      name: "huge.bin",
      path: "huge.bin",
      data: oversizedData,
    };
    const manyAtts = Array.from({ length: MAX_PERSISTED_ATTACHMENTS_PER_DRAFT + 1 }, (_, i) =>
      makeFileAttachment(`att-${i}`, `f-${i}.txt`),
    );

    useComposerStore.getState().addAttachments(newKey, [oversizedAtt, ...manyAtts]);
    expect(useComposerStore.getState().storageWarning).toBe("cap_exceeded");
    expect(getDraft(useComposerStore.getState(), newKey).attachments).toHaveLength(
      MAX_PERSISTED_ATTACHMENTS_PER_DRAFT + 2,
    );
    expect(readScopedComposerDrafts()[newKey]?.attachments).toHaveLength(
      MAX_PERSISTED_ATTACHMENTS_PER_DRAFT,
    );
  });

  it("guarantees 0 duplicate sends on rapid double-submit and error-then-retry while clearing scoped storage after success", async () => {
    const session = makeSession({
      id: "sess-retry-1",
      purpose: "Retry test",
      workKey: "task:retry-1",
      role: "agent",
      provider: "codex",
      status: "idle",
    });
    const client = createMockClient();
    let attempt = 0;
    const resolvers: Array<() => void> = [];
    client.sendMessage = vi.fn(async () => {
      attempt += 1;
      if (attempt === 1) {
        throw new Error("Transient failure");
      }
      await new Promise<void>((resolve) => {
        resolvers.push(resolve);
      });
    });

    const att = makeFileAttachment("att-retry", "retry.txt", "retry-payload");
    useComposerStore.getState().setText(session.id, "@README.md retry once");
    useComposerStore.getState().addAttachments(session.id, [att]);

    renderWithClient(<SessionComposer session={session} running={false} />, client);
    const sendBtn = screen.getByRole("button", { name: "Send" });

    fireEvent.click(sendBtn);
    await waitFor(() => expect(client.sendMessage).toHaveBeenCalledTimes(1));
    await waitFor(() => {
      const restored = getDraft(useComposerStore.getState(), session.id);
      expect(restored.text).toBe("@README.md retry once");
      expect(restored.attachments).toEqual([att]);
    });
    expect(readScopedComposerDrafts()[session.id]?.attachments).toEqual([att]);

    fireEvent.click(sendBtn);
    fireEvent.click(sendBtn);
    await waitFor(() => expect(client.sendMessage).toHaveBeenCalledTimes(2));

    for (const resolve of resolvers) resolve();
    await waitFor(() => {
      expect(getDraft(useComposerStore.getState(), session.id)).toEqual({
        text: "",
        attachments: [],
      });
    });
    expect(readScopedComposerDrafts()[session.id]).toBeUndefined();
    expect(client.sendMessage).toHaveBeenCalledTimes(2);
  });

  it("preserves drafts across server restarts with new ephemeral serverId and instanceId while purging on persistent environment or account switch", async () => {
    const newKey = newSessionDraftKey("proj-restart");
    const sessionKey = "sess-restart-1";
    const att = makeFileAttachment("att-restart", "restart.txt", "keep-across-restart");

    useConnectionStore.setState({
      auth: "ok",
      socket: "open",
      disconnected: false,
      hostInstanceId: "boot-inst-1",
      hostEnvironmentId: null,
      accountScope: null,
    });

    const baseClient = createMockClient();
    const initialSnap = await baseClient.getSnapshot();
    let bootSeq = 1;
    const subscribeRef: { current: ((msg: unknown) => void) | null } = { current: null };
    const httpLikeClient = {
      ...baseClient,
      kind: "http" as const,
      getSnapshot: vi.fn(async () => ({
        ...initialSnap,
        seq: initialSnap.seq + bootSeq,
        afInboxVersion: {
          serverId: `ephemeral-server-${bootSeq}`,
          revision: bootSeq,
        },
      })),
      getHealth: vi.fn(async () => ({
        ok: true as const,
        name: "agentflow" as const,
        version: "0.1.0",
        uptimeSec: 1,
        instanceId: `boot-inst-${bootSeq}`,
      })),
      subscribe: vi.fn((_seq: number, handler: (msg: unknown) => void) => {
        subscribeRef.current = handler;
        return () => {
          subscribeRef.current = null;
        };
      }),
    };

    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(JSON.stringify({ ok: true, schema: 1, environmentId: "env-same-datadir" }), {
        status: 200,
        headers: { "content-type": "application/json" },
      }),
    );

    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const stop = startRealtime(
      httpLikeClient as unknown as Parameters<typeof startRealtime>[0],
      queryClient,
    );

    try {
      await waitFor(() => {
        expect(useConnectionStore.getState().hostEnvironmentId).toBe("env-same-datadir");
      });
      expect(useConnectionStore.getState().accountScope).toBeNull();

      useComposerStore.getState().setText(newKey, "@README.md survives server restart");
      useComposerStore.getState().addAttachments(newKey, [att]);
      useComposerStore.getState().setText(sessionKey, "@package.json survives server restart");
      useComposerStore.getState().addAttachments(sessionKey, [att]);

      bootSeq = 2;
      subscribeRef.current?.({
        type: "resync",
        reason: "server_restarted",
        seq: initialSnap.seq + 2,
      });
      useConnectionStore.getState().markHealthy(Date.now(), { instanceId: "boot-inst-2" });

      await waitFor(() => {
        expect(httpLikeClient.getSnapshot).toHaveBeenCalledTimes(2);
      });
      expect(useConnectionStore.getState().accountScope).toBeNull();
      expect(useConnectionStore.getState().hostEnvironmentId).toBe("env-same-datadir");
      expect(getDraft(useComposerStore.getState(), newKey)).toEqual({
        text: "@README.md survives server restart",
        attachments: [att],
      });
      expect(getDraft(useComposerStore.getState(), sessionKey)).toEqual({
        text: "@package.json survives server restart",
        attachments: [att],
      });

      useComposerStore.setState({ drafts: {} });
      await useComposerStore.persist.rehydrate();
      expect(getDraft(useComposerStore.getState(), newKey)).toEqual({
        text: "@README.md survives server restart",
        attachments: [att],
      });
      expect(getDraft(useComposerStore.getState(), sessionKey)).toEqual({
        text: "@package.json survives server restart",
        attachments: [att],
      });

      useConnectionStore.getState().setHostEnvironmentId("env-different-datadir");
      expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
      expect(getDraft(useComposerStore.getState(), newKey)).toEqual({ text: "", attachments: [] });
      expect(getDraft(useComposerStore.getState(), sessionKey)).toEqual({
        text: "",
        attachments: [],
      });

      useConnectionStore.getState().setAccountScope("acct-alpha");
      useComposerStore.getState().setText(sessionKey, "@secret.md acct-alpha");
      useComposerStore.getState().addAttachments(sessionKey, [att]);
      useConnectionStore.getState().setAccountScope("acct-beta");
      expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
      expect(getDraft(useComposerStore.getState(), sessionKey)).toEqual({
        text: "",
        attachments: [],
      });
    } finally {
      stop();
    }
  });

  it("preserves drafts when revoking another device or when revoke fails, and purges only on confirmed self-revoke or sign-out", async () => {
    const draftKey = newSessionDraftKey("proj-revoke");
    const att = makeFileAttachment("att-revoke", "keep.txt", "unsent-work");
    const responses: Array<unknown | Error> = [
      { ok: true, revoked: true, id: "dev-other-phone" },
      new ApiRequestError(403, "forbidden", "Forbidden"),
      new Error("Server error 500"),
      { ok: true, revoked: false, id: "dev-current" },
      { ok: true, revoked: true, id: "dev-mismatch" },
      { ok: true, revoked: true, id: "dev-current" },
      new ApiRequestError(403, "forbidden", "Forbidden"),
      { ok: false },
      { ok: true },
    ];
    const callMock = vi.fn(
      async (_method: string, _path: string, _body: unknown, parse: (v: unknown) => unknown) => {
        const next = responses.shift();
        if (next instanceof Error) throw next;
        return parse(next);
      },
    );
    const fakeFetcher = {
      get: vi.fn(),
      post: vi.fn(),
      call: callMock,
      raw: vi.fn(),
    };
    const netApi = httpNetworkApi(fakeFetcher as unknown as Parameters<typeof httpNetworkApi>[0]);

    useComposerStore.getState().setText(draftKey, "@README.md keep while revoking phone");
    useComposerStore.getState().addAttachments(draftKey, [att]);

    await netApi.signOutDevice("dev-other-phone");
    expect(getDraft(useComposerStore.getState(), draftKey)).toEqual({
      text: "@README.md keep while revoking phone",
      attachments: [att],
    });
    expect(readScopedComposerDrafts()[draftKey]?.attachments).toEqual([att]);

    await expect(netApi.signOutDevice("dev-current", { isCurrent: true })).rejects.toThrow(
      "Forbidden",
    );
    expect(getDraft(useComposerStore.getState(), draftKey)).toEqual({
      text: "@README.md keep while revoking phone",
      attachments: [att],
    });

    await expect(netApi.signOutDevice("dev-current", { isCurrent: true })).rejects.toThrow(
      "Server error 500",
    );
    expect(getDraft(useComposerStore.getState(), draftKey)).toEqual({
      text: "@README.md keep while revoking phone",
      attachments: [att],
    });

    await expect(netApi.signOutDevice("dev-current", { isCurrent: true })).resolves.toEqual({
      ok: true,
      revoked: false,
      id: "dev-current",
    });
    expect(getDraft(useComposerStore.getState(), draftKey)).toEqual({
      text: "@README.md keep while revoking phone",
      attachments: [att],
    });

    await expect(netApi.signOutDevice("dev-current", { isCurrent: true })).resolves.toEqual({
      ok: true,
      revoked: true,
      id: "dev-mismatch",
    });
    expect(getDraft(useComposerStore.getState(), draftKey)).toEqual({
      text: "@README.md keep while revoking phone",
      attachments: [att],
    });

    await expect(netApi.signOutDevice("dev-current", { isCurrent: true })).resolves.toEqual({
      ok: true,
      revoked: true,
      id: "dev-current",
    });
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
    expect(getDraft(useComposerStore.getState(), draftKey)).toEqual({ text: "", attachments: [] });

    useComposerStore.getState().setText(draftKey, "@README.md keep on failed signOutAll");
    useComposerStore.getState().addAttachments(draftKey, [att]);
    await expect(netApi.signOutAll({ includesCurrent: true })).rejects.toThrow("Forbidden");
    expect(getDraft(useComposerStore.getState(), draftKey)).toEqual({
      text: "@README.md keep on failed signOutAll",
      attachments: [att],
    });

    await expect(netApi.signOutAll({ includesCurrent: true })).rejects.toThrow();
    expect(getDraft(useComposerStore.getState(), draftKey)).toEqual({
      text: "@README.md keep on failed signOutAll",
      attachments: [att],
    });

    await expect(netApi.signOutAll({ includesCurrent: true })).resolves.toEqual({ ok: true });
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
    expect(getDraft(useComposerStore.getState(), draftKey)).toEqual({ text: "", attachments: [] });

    useComposerStore.getState().setText(draftKey, "@README.md keep on failed signOut");
    useComposerStore.getState().addAttachments(draftKey, [att]);
    vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(new Response(null, { status: 500 }));
    await httpAuthApi("http://localhost:4317").signOut();
    expect(getDraft(useComposerStore.getState(), draftKey)).toEqual({
      text: "@README.md keep on failed signOut",
      attachments: [att],
    });

    vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(new Response(null, { status: 401 }));
    await httpAuthApi("http://localhost:4317").signOut();
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
    expect(getDraft(useComposerStore.getState(), draftKey)).toEqual({ text: "", attachments: [] });
  });

  it("purges current-device draft on NetworkSettings revoke-all even when subsequent GET fails and invalidates both network queries", async () => {
    const draftKey = newSessionDraftKey("proj-revoke-all-ui");
    const att = makeFileAttachment("att-revoke-all", "all.txt", "revoke-all");
    const client = createMockClient();
    const baseStatus = await client.network.status();
    const currentDeviceStatus = {
      ...baseStatus,
      devices: [
        {
          id: "dev-lan-current",
          label: "Current Browser",
          address: "192.168.1.44",
          createdAt: new Date(Date.now() - 3_600_000).toISOString(),
          lastSeenAt: new Date().toISOString(),
          expiresAt: new Date(Date.now() + 86_400_000).toISOString(),
          current: true,
        },
      ],
    };

    let statusCalls = 0;
    let tailscaleCalls = 0;
    const fakeFetcher = {
      get: vi.fn(),
      post: vi.fn(),
      call: vi.fn(
        async (_method: string, _path: string, _body: unknown, parse: (v: unknown) => unknown) =>
          parse({ ok: true }),
      ),
      raw: vi.fn(),
    };
    const realHttpNetwork = httpNetworkApi(
      fakeFetcher as unknown as Parameters<typeof httpNetworkApi>[0],
    );
    const customClient: CodeDenClient = {
      ...client,
      network: {
        ...client.network,
        status: vi.fn(async () => {
          statusCalls += 1;
          if (statusCalls > 1) {
            throw new ApiRequestError(401, "unauthorized", "Unauthorized");
          }
          return currentDeviceStatus;
        }),
        signOutAll: vi.fn((options) => realHttpNetwork.signOutAll(options)),
        tailscale: {
          ...client.network.tailscale,
          status: vi.fn(async () => {
            tailscaleCalls += 1;
            return client.network.tailscale.status();
          }),
        },
      },
    };

    useComposerStore.getState().setText(draftKey, "@README.md clear on revoke all");
    useComposerStore.getState().addAttachments(draftKey, [att]);

    renderWithClient(<NetworkSettings />, customClient);
    await screen.findByTestId("network-device");
    await waitFor(() => expect(tailscaleCalls).toBeGreaterThanOrEqual(1));
    const statusBefore = statusCalls;
    const tailscaleBefore = tailscaleCalls;

    fireEvent.click(screen.getByRole("button", { name: /Sign out all/i }));

    await waitFor(() => {
      expect(customClient.network.signOutAll).toHaveBeenCalledWith({ includesCurrent: true });
    });
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
    expect(getDraft(useComposerStore.getState(), draftKey)).toEqual({ text: "", attachments: [] });
    await waitFor(() => {
      expect(statusCalls).toBeGreaterThan(statusBefore);
      expect(tailscaleCalls).toBeGreaterThan(tailscaleBefore);
    });
  });
});
