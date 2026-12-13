import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SessionComposer } from "@/components/composer/composer";
import { ComposerBox } from "@/components/composer/composer-box";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { httpAuthApi, httpNetworkApi } from "@/lib/api/network-api";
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

const LEGACY_LOCAL_KEY = "codeden.composer";
import {
  getComposerDraftAuthEpoch,
  readScopedComposerDrafts,
} from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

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
    expect(getDraft(useComposerStore.getState(), sessionKey)).toEqual({ text: "", attachments: [] });
    await useComposerStore.persist.rehydrate();
    expect(getDraft(useComposerStore.getState(), newKey)).toEqual({ text: "", attachments: [] });
    expect(getDraft(useComposerStore.getState(), sessionKey)).toEqual({ text: "", attachments: [] });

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
    expect(getDraft(useComposerStore.getState(), sessionKey)).toEqual({ text: "", attachments: [] });

    useComposerStore.getState().setText(newKey, "@doc.md new host-alpha");
    useComposerStore.getState().addAttachments(newKey, [att]);
    useComposerStore.getState().setText(sessionKey, "@doc.md host-alpha");
    useComposerStore.getState().addAttachments(sessionKey, [att]);
    useConnectionStore.getState().setHostMode("normal", "host-beta");
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
    expect(localStorage.getItem(LEGACY_LOCAL_KEY)).toBeNull();
    expect(readScopedComposerDrafts()).toEqual({});
    expect(getDraft(useComposerStore.getState(), newKey)).toEqual({ text: "", attachments: [] });
    expect(getDraft(useComposerStore.getState(), sessionKey)).toEqual({ text: "", attachments: [] });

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
      call: vi.fn().mockResolvedValue({
        enabled: false,
        hasPassword: false,
        addresses: [],
        devices: [],
        tailscale: { available: false, enabled: false, state: "stopped", url: null, hostname: null },
      }),
      raw: vi.fn(),
    };
    const netApi = httpNetworkApi(fakeFetcher as unknown as Parameters<typeof httpNetworkApi>[0]);
    await netApi.signOutAll();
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
});
