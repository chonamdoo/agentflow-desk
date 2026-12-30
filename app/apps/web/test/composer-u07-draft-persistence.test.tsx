import type { StartSessionResponse } from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as attachmentFiles from "@/components/composer/attachments";
import { SessionComposer } from "@/components/composer/composer";
import { ComposerBox } from "@/components/composer/composer-box";
import { RoleChat } from "@/components/orchestration/role-chat";
import { NetworkSettings } from "@/components/settings/sections-network";
import type { CodeDenClient } from "@/lib/api";
import { ApiRequestError, createFetcher } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { httpAuthApi, httpDraftIdentity, httpNetworkApi } from "@/lib/api/network-api";
import { snapshotKey } from "@/lib/queries";
import { startRealtime } from "@/lib/realtime";
import { NewSessionPage } from "@/routes/new-session";
import { useBotDraftStore } from "@/stores/bot-drafts";
import {
  COMPOSER_SCOPED_DRAFT_STORAGE_KEY,
  type ComposerAttachment,
  draftActionAllowed,
  getDraft,
  hydrateComposerDrafts,
  MAX_PERSISTED_ATTACHMENT_BYTES,
  MAX_PERSISTED_ATTACHMENTS_PER_DRAFT,
  newSessionDraftKey,
  peekFailedDraftClientMessageId,
  purgePersistedComposerDrafts,
  recordFailedDraftSend,
  restoreFailedDraft,
  useComposerStore,
} from "@/stores/composer";
import {
  clearScopedComposerDraftStorage,
  getComposerDraftAuthEpoch,
  readScopedComposerDrafts,
} from "@/stores/composer-draft-storage";
import { type DraftScope, useConnectionStore } from "@/stores/connection";
import { useNewSessionStore } from "@/stores/new-session";
import { isComposerDisabled, readComposerText, setComposerText } from "./composer-test-helpers";
import { renderWithClient } from "./utils";

const LEGACY_LOCAL_KEY = "codeden.composer";
const scope: DraftScope = {
  origin: "http://localhost:4317",
  hostEnvironmentId: "env-same-datadir",
  accountScope: "acct-alpha",
  deviceId: null,
};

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
    hostMode: "normal",
    checkingDrafts: false,
    draftScope: scope,
  });
  useComposerStore.setState({ drafts: {}, storageWarning: null });
});

afterEach(() => {
  vi.restoreAllMocks();
  purgePersistedComposerDrafts();
  useConnectionStore.setState({ auth: "unknown", draftScope: null });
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
    hydrateComposerDrafts();
    expect(getDraft(useComposerStore.getState(), newKey)).toEqual({
      text: "@README.md check new session",
      attachments: [newAtt],
    });
    expect(getDraft(useComposerStore.getState(), sessionKey)).toEqual({
      text: "@package.json follow up existing session",
      attachments: [sessAtt],
    });

    useComposerStore.getState().clear(newKey);
    const afterClearNew = readScopedComposerDrafts()?.drafts ?? {};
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
    hydrateComposerDrafts();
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
      hydrateComposerDrafts();
      expect(getDraft(useComposerStore.getState(), "sess-restricted").attachments).toEqual([att]);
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
    localStorage.setItem("codeden.new-session", JSON.stringify({ state: { drafts: {} } }));
    localStorage.setItem("other.new-session", "unrelated");
    const epochBefore401 = getComposerDraftAuthEpoch();
    useConnectionStore.getState().setAuth("unauthorized");
    expect(getComposerDraftAuthEpoch()).toBeGreaterThan(epochBefore401);
    expect(localStorage.getItem("codeden.new-session")).toBeNull();
    expect(localStorage.getItem("other.new-session")).toBe("unrelated");
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
    expect(localStorage.getItem(LEGACY_LOCAL_KEY)).toBeNull();
    expect(getDraft(useComposerStore.getState(), newKey)).toEqual({ text: "", attachments: [] });
    expect(getDraft(useComposerStore.getState(), sessionKey)).toEqual({
      text: "",
      attachments: [],
    });
    hydrateComposerDrafts();
    expect(getDraft(useComposerStore.getState(), newKey)).toEqual({ text: "", attachments: [] });
    expect(getDraft(useComposerStore.getState(), sessionKey)).toEqual({
      text: "",
      attachments: [],
    });

    useConnectionStore.setState({
      auth: "ok",
      hostInstanceId: "host-alpha",
      draftScope: scope,
    });
    useComposerStore.getState().setText(newKey, "@doc.md new acct-alpha");
    useComposerStore.getState().addAttachments(newKey, [att]);
    useComposerStore.getState().setText(sessionKey, "@doc.md acct-alpha");
    useComposerStore.getState().addAttachments(sessionKey, [att]);
    expect(readScopedComposerDrafts()?.drafts[sessionKey]?.attachments).toHaveLength(1);
    expect(readScopedComposerDrafts()?.drafts[newKey]?.text).toBe("@doc.md new acct-alpha");

    useConnectionStore.setState({ draftScope: { ...scope, accountScope: "acct-beta" } });
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
    expect(localStorage.getItem(LEGACY_LOCAL_KEY)).toBeNull();
    expect(readScopedComposerDrafts()).toBeNull();
    expect(getDraft(useComposerStore.getState(), newKey)).toEqual({ text: "", attachments: [] });
    expect(getDraft(useComposerStore.getState(), sessionKey)).toEqual({
      text: "",
      attachments: [],
    });

    useComposerStore.getState().setText(newKey, "@doc.md new host-alpha");
    useComposerStore.getState().addAttachments(newKey, [att]);
    useComposerStore.getState().setText(sessionKey, "@doc.md host-alpha");
    useComposerStore.getState().addAttachments(sessionKey, [att]);
    useConnectionStore.setState({
      hostInstanceId: "host-beta",
      draftScope: { ...scope, accountScope: "acct-beta", hostEnvironmentId: "env-beta" },
    });
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
    expect(localStorage.getItem(LEGACY_LOCAL_KEY)).toBeNull();
    expect(readScopedComposerDrafts()).toBeNull();
    expect(getDraft(useComposerStore.getState(), newKey)).toEqual({ text: "", attachments: [] });
    expect(getDraft(useComposerStore.getState(), sessionKey)).toEqual({
      text: "",
      attachments: [],
    });

    useComposerStore.getState().setText(newKey, "@doc.md before signout");
    useComposerStore.getState().addAttachments(newKey, [att]);
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      Response.json({ remote: false, signedIn: false, networkEnabled: false }),
    );
    await httpAuthApi("http://localhost:4317").status();
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
    expect(localStorage.getItem(LEGACY_LOCAL_KEY)).toBeNull();
    expect(getDraft(useComposerStore.getState(), newKey)).toEqual({ text: "", attachments: [] });

    useConnectionStore.setState({ auth: "ok", draftScope: scope });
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

  it.each([
    { origin: "http://other.example" },
    { hostEnvironmentId: "another-installation" },
    { accountScope: "acct-beta" },
    { accountScope: null },
    { deviceId: "device-beta" },
  ])("does not reveal or adopt a different scope on F5: %j", (replacement) => {
    const key = newSessionDraftKey("p1");
    useComposerStore.getState().setText(key, "@README.md private");
    useComposerStore.getState().addAttachments(key, [makeFileAttachment("att", "private.txt")]);
    useNewSessionStore.getState().setWorkKey("p1", "private-key");
    const raw = sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY);
    expect(raw).toContain("private.txt");
    useConnectionStore.getState().setAuth("unknown");
    purgePersistedComposerDrafts();
    sessionStorage.setItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY, raw ?? "");
    hydrateComposerDrafts();
    expect(getDraft(useComposerStore.getState(), key)).toEqual({ text: "", attachments: [] });
    expect(useNewSessionStore.getState().drafts).toEqual({});
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBe(raw);
    useConnectionStore.setState({ auth: "ok", draftScope: { ...scope, ...replacement } });
    expect(getDraft(useComposerStore.getState(), key)).toEqual({ text: "", attachments: [] });
    expect(useNewSessionStore.getState().drafts).toEqual({});
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
  });

  it("keeps issue links with the PM and starter drafts until send or session expiry", () => {
    const issue = { repo: "owner/project", number: 9, title: "Review issue", syncedAt: null };
    const key = "role:pm:p1";
    useComposerStore.getState().setText(key, "@README.md for PM");
    useComposerStore.getState().setPmIssue(key, issue);
    useNewSessionStore.getState().setStarterIssue("p1", issue);
    useNewSessionStore.getState().setWorkKey("p1", "issue:9");
    const raw = sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY);
    useConnectionStore.getState().setAuth("unknown");
    purgePersistedComposerDrafts();
    sessionStorage.setItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY, raw ?? "");
    useConnectionStore.setState({ auth: "ok", draftScope: scope });
    expect(getDraft(useComposerStore.getState(), key)).toEqual({
      text: "@README.md for PM",
      attachments: [],
      pmIssue: issue,
    });
    expect(useNewSessionStore.getState().drafts.p1).toMatchObject({
      starterIssue: issue,
      workKey: "issue:9",
    });
    useComposerStore.getState().clear(key);
    expect(getDraft(useComposerStore.getState(), key).pmIssue).toBeUndefined();
    useConnectionStore.getState().setAuth("unauthorized");
    expect(useNewSessionStore.getState().drafts).toEqual({});
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
  });

  it("does not redirect restored text to Home or to a replacement project with the same ID", async () => {
    const client = createMockClient();
    const snapshot = await client.getSnapshot();
    const session = snapshot.sessions.find((s) => s.role === "orchestrator" && !s.archivedAt);
    const project = snapshot.projects.find((p) => p.id === "p-storefront");
    if (!session || !project) throw new Error("Expected active Home and project");
    client.getSnapshot = async () => snapshot;
    const direct = vi.spyOn(client.orchestration, "sendHomeProjectRequest");
    const general = vi.spyOn(client, "sendMessage");
    const home = vi.spyOn(client.orchestration, "send");
    useComposerStore.getState().setRecipient(session.id, {
      id: project.id,
      createdAt: "2020-01-01T00:00:00Z",
    });
    useComposerStore.getState().setText(session.id, "Private PM request");
    useComposerStore.setState({ drafts: {} });
    hydrateComposerDrafts();
    renderWithClient(<RoleChat kind="orchestrator" projectId={null} empty={() => null} />, client, {
      withRouter: true,
    });
    const box = await waitFor(() => {
      const el = screen.getByLabelText("Message");
      expect(readComposerText(el)).toBe("Private PM request");
      return el;
    });
    fireEvent.keyDown(box, { key: "Enter" });
    await screen.findByTestId("home-project-request-error");
    expect(direct).not.toHaveBeenCalled();
    expect(general).not.toHaveBeenCalled();
    expect(home).not.toHaveBeenCalled();
    expect(readComposerText(box)).toBe("Private PM request");
  });

  it("keeps a paused project draft and sends only once after the user's explicit retry", async () => {
    const client = createMockClient();
    const snapshot = await client.getSnapshot();
    const projectId = "p-storefront";
    const key = newSessionDraftKey(projectId);
    const att = makeFileAttachment("a", "hold.txt");
    const started = vi
      .fn<CodeDenClient["startSession"]>()
      .mockResolvedValue({ status: "started", sessionId: "s-new" });
    client.startSession = started;
    client.getSnapshot = async () => ({
      ...snapshot,
      projects: snapshot.projects.map((p) => (p.id === projectId ? { ...p, killSwitch: true } : p)),
    });
    useComposerStore.getState().setText(key, "@README.md held");
    useComposerStore.getState().addAttachments(key, [att]);
    const { queryClient } = renderWithClient(<NewSessionPage projectId={projectId} />, client, {
      withRouter: true,
    });
    const box = await screen.findByRole("combobox", { name: "Message" });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(started).not.toHaveBeenCalled();
    act(() => {
      useConnectionStore.getState().setHostMode("boot-hold");
      queryClient.setQueryData(snapshotKey, snapshot);
    });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(started).not.toHaveBeenCalled();
    expect(readScopedComposerDrafts()?.drafts[key]).toEqual({
      text: "@README.md held",
      attachments: [att],
    });
    act(() => useConnectionStore.getState().setHostMode("normal"));
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "Send" }).hasAttribute("disabled")).toBe(false),
    );
    expect(started).not.toHaveBeenCalled();
    fireEvent.keyDown(box, { key: "Enter" });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(started).toHaveBeenCalledTimes(1));
    expect(started).toHaveBeenCalledWith(
      expect.objectContaining({
        projectId,
        input: expect.objectContaining({
          text: "@README.md held",
          attachments: [expect.objectContaining({ name: "hold.txt" })],
        }),
      }),
    );
  });

  it("locks on 401 headers even if the response body has not arrived", async () => {
    const body = Promise.withResolvers<unknown>();
    const response = new Response(null, { status: 401 });
    const readBody = vi.spyOn(response, "json").mockReturnValue(body.promise);
    vi.spyOn(globalThis, "fetch").mockResolvedValue(response);
    useComposerStore.getState().setText("s1", "unsent private message");
    const pending = createFetcher(scope.origin).get("/projects");
    await waitFor(() => expect(readBody).toHaveBeenCalled());
    expect(useConnectionStore.getState().auth).toBe("unauthorized");
    expect(getDraft(useComposerStore.getState(), "s1")).toEqual({ text: "", attachments: [] });
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
    body.resolve({ error: { code: "sign_in_required" } });
    await expect(pending).rejects.toMatchObject({ status: 401, code: "sign_in_required" });
  });

  it("does not treat an explicit signed-out identity as a transient metadata failure", async () => {
    const client = createMockClient();
    const status = await client.network.status();
    vi.spyOn(globalThis, "fetch").mockImplementation(async (url) => {
      switch (url) {
        case `${scope.origin}/.well-known/afdesk/environment`:
          return Response.json({
            ok: true,
            schema: 1,
            instanceId: "boot",
            environmentId: scope.hostEnvironmentId,
          });
        case `${scope.origin}/api/auth/status`:
          return Response.json({ signedIn: false });
        case `${scope.origin}/api/network`:
          return Response.json(status);
        default:
          throw new Error(`Unexpected URL: ${url}`);
      }
    });
    useComposerStore.getState().setText("s1", "unsent private message");
    const identity = httpDraftIdentity(scope.origin);
    await expect(
      identity.read(new AbortController().signal, () => {
        useConnectionStore.getState().setAuth("unauthorized");
      }),
    ).rejects.toMatchObject({ status: 401 });
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
    expect(getDraft(useComposerStore.getState(), "s1").text).toBe("");
  });

  it("ignores a late 401 from the previous account but locks the current session on 401", async () => {
    const delayed = Promise.withResolvers<Response>();
    vi.spyOn(globalThis, "fetch")
      .mockReturnValueOnce(delayed.promise)
      .mockResolvedValueOnce(new Response(null, { status: 401 }));
    const http = createFetcher(scope.origin, () => {
      useConnectionStore.getState().setAuth("unauthorized");
    });
    const request = http.get("/projects");
    useConnectionStore.setState({ draftScope: { ...scope, accountScope: "acct-beta" } });
    useComposerStore.getState().setText("s1", "Beta draft");
    delayed.resolve(new Response(null, { status: 401 }));
    await expect(request).rejects.toMatchObject({ status: 401 });
    expect(getDraft(useComposerStore.getState(), "s1").text).toBe("Beta draft");
    await expect(http.get("/projects")).rejects.toMatchObject({ status: 401 });
    expect(useConnectionStore.getState().auth).toBe("unauthorized");
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
  });

  it("purges when a protected request returns 401 even if metadata failed first", async () => {
    const client = createMockClient();
    const snapshot = await client.getSnapshot();
    const network = Promise.withResolvers<Response>();
    useComposerStore.getState().setText("s1", "unsent private message");
    vi.spyOn(globalThis, "fetch").mockImplementation(async (url) => {
      switch (url) {
        case `${scope.origin}/.well-known/afdesk/environment`:
          return new Response(null, { status: 503 });
        case `${scope.origin}/api/auth/status`:
          return Response.json({ authenticated: true, mode: "loopback" });
        case `${scope.origin}/api/network`:
          return network.promise;
        default:
          throw new Error(`Unexpected URL: ${url}`);
      }
    });
    const queries = new QueryClient();
    const draftIdentity = httpDraftIdentity(scope.origin);
    const read = vi.spyOn(draftIdentity, "read");
    const stop = startRealtime(
      { ...client, draftIdentity, getSnapshot: async () => snapshot },
      queries,
    );
    try {
      await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
      await expect(read.mock.results[0]?.value).rejects.toMatchObject({ status: 503 });
      expect(useConnectionStore.getState().checkingDrafts).toBe(true);
      expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toContain("unsent private");
      expect(getDraft(useComposerStore.getState(), "s1").text).toBe("");
      network.resolve(new Response(null, { status: 401 }));
      await waitFor(() => expect(useConnectionStore.getState().auth).toBe("unauthorized"));
      expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
    } finally {
      stop();
      queries.clear();
    }
  });

  it.each(["network", "timeout", "wrong instance"])(
    "locks edits until a matching heartbeat retries verification after %s",
    async (failure) => {
      const client = createMockClient();
      const snapshot = await client.getSnapshot();
      const pending = Promise.withResolvers<{ scope: DraftScope; instanceId: string }>();
      const read = vi
        .fn<NonNullable<CodeDenClient["draftIdentity"]>["read"]>()
        .mockResolvedValueOnce({ scope, instanceId: "boot-a" })
        .mockReturnValueOnce(pending.promise)
        .mockResolvedValueOnce({ scope, instanceId: "boot-b" });
      const draftIdentity = { origin: scope.origin, read };
      const queries = new QueryClient();
      const stop = startRealtime(
        { ...client, draftIdentity, getSnapshot: async () => snapshot },
        queries,
      );
      try {
        await waitFor(() => expect(useConnectionStore.getState().draftScope).toEqual(scope));
        const key = "role:orchestrator";
        const recipient = { id: "p1", createdAt: snapshot.generatedAt };
        const attachment = makeFileAttachment("a", "private.txt");
        useComposerStore.getState().setRecipient(key, recipient);
        useComposerStore.getState().setText(key, "@README.md private");
        useComposerStore.getState().addAttachments(key, [attachment]);
        useNewSessionStore.getState().setWorkKey("p1", "issue:9");
        const saved = sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY);
        renderWithClient(
          <ComposerBox draftKey={key} placeholder="Ask" onKeyDown={() => {}}>
            <span />
          </ComposerBox>,
        );
        const box = screen.getByRole("textbox", { name: "Message" });
        vi.useFakeTimers();
        await act(async () => {
          useConnectionStore.getState().markHealthy(1, { instanceId: "boot-b" });
          if (failure === "timeout") await vi.advanceTimersByTimeAsync(8_000);
          else if (failure === "network") pending.reject(new TypeError("Offline"));
          else pending.resolve({ scope, instanceId: "boot-a" });
        });
        expect(read).toHaveBeenCalledTimes(2);
        expect(isComposerDisabled(box)).toBe(true);
        expect(draftActionAllowed(getComposerDraftAuthEpoch())).toBe(false);
        act(() => {
          useComposerStore.getState().setText(key, "accidental overwrite");
          useComposerStore.getState().setRecipient(key, undefined);
          useNewSessionStore.getState().setWorkKey("p1", "other");
        });
        expect(getDraft(useComposerStore.getState(), key)).toEqual({ text: "", attachments: [] });
        expect(useNewSessionStore.getState().drafts).toEqual({});
        expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBe(saved);
        await act(async () => {
          useConnectionStore.getState().markHealthy(2, { instanceId: "boot-b" });
        });
        expect(read).toHaveBeenCalledTimes(3);
        expect(box.matches(":disabled")).toBe(false);
        expect(getDraft(useComposerStore.getState(), key)).toEqual({
          text: "@README.md private",
          recipient,
          attachments: [attachment],
        });
        expect(useNewSessionStore.getState().drafts.p1?.workKey).toBe("issue:9");
      } finally {
        vi.useRealTimers();
        stop();
        queries.clear();
      }
    },
  );

  it("rejects stale new-session option writes while signed out", () => {
    const store = useNewSessionStore.getState();
    useConnectionStore.getState().setAuth("unauthorized");
    store.setChoice("p1", { accountId: "expired" });
    store.setWorkKey("p1", "private");
    store.setStarterIssue("p1", { repo: "test/repo", number: 9, title: "Private", syncedAt: null });
    store.setFirstMessage("s1", { text: "private" });
    useConnectionStore.setState({ auth: "ok", draftScope: { ...scope, accountScope: "other" } });
    expect(useNewSessionStore.getState().drafts).toEqual({});
    expect(useNewSessionStore.getState().firstMessages).toEqual({});
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
  });

  it("accepts a fresh file selection after the storage epoch changes without a draft edit", async () => {
    const key = "s1";
    renderWithClient(
      <ComposerBox draftKey={key} placeholder="Ask" onKeyDown={() => {}}>
        <span />
      </ComposerBox>,
    );
    act(() => clearScopedComposerDraftStorage());
    const read = vi.spyOn(attachmentFiles, "filesToAttachments");
    fireEvent.paste(screen.getByRole("textbox", { name: "Message" }), {
      clipboardData: { files: [new File(["next"], "next.txt")] },
    });
    await act(async () => {
      await read.mock.results[0]?.value;
    });
    expect(getDraft(useComposerStore.getState(), key).attachments[0]?.name).toBe("next.txt");
  });

  it.each(["same", "replacement"])(
    "restores a failed send before reload only for the %s recipient",
    (target) => {
      const key = "role:orchestrator";
      const recipient = { id: "p1", createdAt: "2026-01-01T00:00:00Z" };
      const attachment = makeFileAttachment("a", "private.txt");
      useComposerStore.getState().setRecipient(key, recipient);
      useComposerStore.getState().setText(key, "Private message");
      useComposerStore.getState().addAttachments(key, [attachment]);
      const submitted = getDraft(useComposerStore.getState(), key);
      useComposerStore.getState().clear(key);
      if (target === "replacement") {
        useComposerStore.getState().setRecipient(key, {
          ...recipient,
          createdAt: "2026-02-01T00:00:00Z",
        });
      }
      useComposerStore.setState({ drafts: {} });
      hydrateComposerDrafts();
      useConnectionStore.setState({ draftScope: null, checkingDrafts: true });
      restoreFailedDraft(key, submitted);
      expect(getDraft(useComposerStore.getState(), key)).toEqual({ text: "", attachments: [] });
      const saved = sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY);
      purgePersistedComposerDrafts();
      sessionStorage.setItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY, saved ?? "");
      useConnectionStore.setState({ draftScope: scope, checkingDrafts: false });
      const restored = getDraft(useComposerStore.getState(), key);
      if (target === "same") expect(restored).toEqual(submitted);
      else {
        expect(restored.text).toBe("");
        expect(restored.attachments).toEqual([]);
        expect(restored.recipient?.createdAt).toBe("2026-02-01T00:00:00Z");
      }
    },
  );

  it("rejects a delayed identity from a previous connection and a lookup completed after 401", async () => {
    const client = createMockClient();
    const snapshot = await client.getSnapshot();
    const queryClient = new QueryClient();
    const first = Promise.withResolvers<{ scope: DraftScope; instanceId: string }>();
    const second = Promise.withResolvers<{ scope: DraftScope; instanceId: string }>();
    const read = vi.fn().mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
    const start = () =>
      startRealtime(
        {
          ...client,
          draftIdentity: { origin: scope.origin, read },
          getSnapshot: async () => snapshot,
        },
        queryClient,
      );
    useComposerStore.getState().setText("s1", "@private.md old connection");
    const stopFirst = start();
    await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
    expect(getDraft(useComposerStore.getState(), "s1").text).toBe("");
    stopFirst();
    const stopSecond = start();
    try {
      await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
      first.resolve({ scope, instanceId: "old" });
      await first.promise;
      expect(getDraft(useComposerStore.getState(), "s1").text).toBe("");
      expect(useConnectionStore.getState().draftScope).toBeNull();
      useConnectionStore.getState().setAuth("unauthorized");
      second.resolve({ scope, instanceId: "new" });
      await second.promise;
      expect(useConnectionStore.getState().auth).toBe("unauthorized");
      expect(useConnectionStore.getState().draftScope).toBeNull();
      expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
      expect(getDraft(useComposerStore.getState(), "s1").text).toBe("");
    } finally {
      stopSecond();
      queryClient.clear();
    }
  });

  it("restores the recipient and attachments only after a matching live identity lookup", async () => {
    const client = createMockClient();
    const snapshot = await client.getSnapshot();
    const status = await client.network.status();
    const authenticated = { ...scope, accountScope: '["alice",null]', deviceId: "phone" };
    const key = "role:orchestrator";
    const recipient = { id: "p1", createdAt: snapshot.generatedAt };
    const attachment = makeFileAttachment("a", "before-reload.txt");
    useConnectionStore.setState({ draftScope: authenticated });
    useComposerStore.getState().setRecipient(key, recipient);
    useComposerStore.getState().setText(key, "@README.md private");
    useComposerStore.getState().addAttachments(key, [attachment]);
    const raw = sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY);
    useConnectionStore.getState().setAuth("unknown");
    purgePersistedComposerDrafts();
    sessionStorage.setItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY, raw ?? "");
    const access = Promise.withResolvers<Response>();
    const network = {
      ...status,
      remote: true,
      devices: [
        {
          id: "phone",
          label: "Phone",
          address: "192.168.1.4",
          current: true,
          createdAt: snapshot.generatedAt,
          expiresAt: snapshot.generatedAt,
          lastSeenAt: null,
        },
      ],
    };
    const fetch = vi.spyOn(globalThis, "fetch").mockImplementation(async (url) => {
      switch (url) {
        case `${scope.origin}/.well-known/afdesk/environment`:
          return Response.json({
            ok: true,
            schema: 1,
            instanceId: "boot",
            environmentId: scope.hostEnvironmentId,
          });
        case `${scope.origin}/api/auth/status`:
          return Response.json({ userId: "alice", authenticated: true, remote: true });
        case `${scope.origin}/api/network`:
          return access.promise;
        default:
          throw new Error(`Unexpected URL: ${url}`);
      }
    });
    const queryClient = new QueryClient();
    const stop = startRealtime(
      {
        ...client,
        draftIdentity: httpDraftIdentity(scope.origin),
        getSnapshot: async () => snapshot,
      },
      queryClient,
    );
    try {
      await waitFor(() => expect(fetch).toHaveBeenCalledTimes(3));
      expect(getDraft(useComposerStore.getState(), key)).toEqual({ text: "", attachments: [] });
      expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBe(raw);
      access.resolve(Response.json(network));
      await waitFor(() => expect(useConnectionStore.getState().draftScope).toEqual(authenticated));
      expect(getDraft(useComposerStore.getState(), key)).toEqual({
        text: "@README.md private",
        recipient,
        attachments: [attachment],
      });
    } finally {
      stop();
      queryClient.clear();
    }
  });

  it.each(["same", "expired", "replaced"])(
    "isolates a file read that finishes during revalidation: %s identity",
    async (identity) => {
      const key = "role:orchestrator";
      const recipient = { id: "p1", createdAt: "2026-01-01T00:00:00Z" };
      const original = makeFileAttachment("first", "original.txt");
      useComposerStore.getState().setRecipient(key, recipient);
      useComposerStore.getState().setText(key, "@README.md private");
      useComposerStore.getState().addAttachments(key, [original]);
      renderWithClient(
        <ComposerBox draftKey={key} placeholder="Ask" onKeyDown={() => {}}>
          <span />
        </ComposerBox>,
      );
      const read = vi.spyOn(attachmentFiles, "filesToAttachments");
      const file = new File(["next"], "next.txt", { type: "text/plain" });
      fireEvent.paste(screen.getByRole("textbox", { name: "Message" }), {
        clipboardData: { files: [file] },
      });
      expect(read).toHaveBeenCalledWith([file], [original]);
      await act(async () => {
        useConnectionStore.setState({ draftScope: null, checkingDrafts: true });
        if (identity === "expired") useConnectionStore.getState().setAuth("unauthorized");
        await read.mock.results[0]?.value;
      });
      expect(getDraft(useComposerStore.getState(), key)).toEqual({ text: "", attachments: [] });
      act(() => {
        useConnectionStore.setState({
          auth: "ok",
          draftScope: identity === "replaced" ? { ...scope, hostEnvironmentId: "other" } : scope,
          checkingDrafts: false,
        });
      });
      if (identity !== "same") {
        expect(getDraft(useComposerStore.getState(), key)).toEqual({ text: "", attachments: [] });
        expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
        return;
      }
      const restored = getDraft(useComposerStore.getState(), key);
      expect(restored).toEqual({
        text: "@README.md private",
        recipient,
        attachments: [original, expect.objectContaining({ name: "next.txt", data: btoa("next") })],
      });
      expect(readScopedComposerDrafts()?.drafts[key]).toEqual(restored);
    },
  );

  it.each(["unchanged", "edited", "signed out"])(
    "consumes only the matching start that succeeds during revalidation: %s draft",
    async (change) => {
      const projectId = "p-storefront";
      const key = newSessionDraftKey(projectId);
      const client = createMockClient();
      const snapshot = await client.getSnapshot();
      const sessionId = snapshot.sessions[0]?.id;
      if (!sessionId) throw new Error("Expected a session in the snapshot");
      client.getSnapshot = async () => snapshot;
      const request = Promise.withResolvers<StartSessionResponse>();
      const start = vi.fn(() => request.promise);
      client.startSession = start;
      const attachment = makeFileAttachment("a", "original.txt");
      useComposerStore.getState().setText("other", "other conversation");
      useComposerStore.getState().setText(key, "@README.md start");
      useComposerStore.getState().addAttachments(key, [attachment]);
      useNewSessionStore.getState().setWorkKey(projectId, "issue:9");
      const { queryClient } = renderWithClient(<NewSessionPage projectId={projectId} />, client, {
        withRouter: true,
      });
      const box = await screen.findByRole("combobox", { name: "Message" });
      fireEvent.keyDown(box, { key: "Enter" });
      fireEvent.keyDown(box, { key: "Enter" });
      await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
      if (change === "edited") setComposerText(box, "Next task");
      act(() => {
        useConnectionStore.setState({ draftScope: null, checkingDrafts: true });
        if (change === "signed out") useConnectionStore.getState().setAuth("unauthorized");
      });
      request.resolve({ status: "started", sessionId });
      await waitFor(() => expect(queryClient.isMutating()).toBe(0));
      expect(useNewSessionStore.getState().firstMessages).toEqual({});
      if (change === "unchanged") {
        const saved = sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY);
        expect(saved).toContain("other conversation");
        expect(saved).not.toContain("original.txt");
        expect(saved).not.toContain("issue:9");
      }
      act(() => {
        useConnectionStore.setState({ auth: "ok", draftScope: scope, checkingDrafts: false });
      });
      expect(start).toHaveBeenCalledTimes(1);
      if (change === "signed out") {
        expect(useNewSessionStore.getState().firstMessages).toEqual({});
        expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
        return;
      }
      expect(useNewSessionStore.getState().firstMessages[sessionId]).toMatchObject({
        text: "@README.md start",
        attachments: [{ name: "original.txt" }],
      });
      expect(getDraft(useComposerStore.getState(), "other").text).toBe("other conversation");
      if (change === "edited") {
        expect(getDraft(useComposerStore.getState(), key)).toEqual({
          text: "Next task",
          attachments: [attachment],
        });
        expect(useNewSessionStore.getState().drafts[projectId]?.workKey).toBe("issue:9");
        return;
      }
      expect(getDraft(useComposerStore.getState(), key)).toEqual({ text: "", attachments: [] });
      expect(useNewSessionStore.getState().drafts[projectId]).toBeUndefined();
      expect(readScopedComposerDrafts()?.drafts[key]).toBeUndefined();
      expect(readScopedComposerDrafts()?.newSessions[projectId]).toBeUndefined();
    },
  );

  it("does not replay a rejected send after a different user has signed in", async () => {
    const client = createMockClient();
    const session = makeSession({
      id: "s-expired",
      role: "agent",
      status: "idle",
      purpose: "Expired session",
      workKey: "test:expired",
      provider: "codex",
    });
    const request = Promise.withResolvers<never>();
    client.sendMessage = vi.fn(() => request.promise);
    useComposerStore.getState().setText(session.id, "@README.md private");
    useComposerStore.getState().addAttachments(session.id, [makeFileAttachment("a", "private")]);
    renderWithClient(<SessionComposer session={session} running={false} />, client, {
      withRouter: true,
    });
    fireEvent.keyDown(await screen.findByRole("combobox"), { key: "Enter" });
    await waitFor(() => expect(client.sendMessage).toHaveBeenCalledTimes(1));
    await act(async () => {
      useConnectionStore.getState().setAuth("unauthorized");
      useConnectionStore.setState({ auth: "ok", draftScope: { ...scope, accountScope: "other" } });
      request.reject(new ApiRequestError(401, "unauthorized", "Expired"));
      await request.promise.catch(() => undefined);
    });
    expect(getDraft(useComposerStore.getState(), session.id)).toEqual({
      text: "",
      attachments: [],
    });
    expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
    expect(client.sendMessage).toHaveBeenCalledTimes(1);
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

    expect(readScopedComposerDrafts()).toBeNull();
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
    const manyAtts = Array.from({ length: MAX_PERSISTED_ATTACHMENTS_PER_DRAFT - 1 }, (_, i) =>
      makeFileAttachment(`att-${i}`, `f-${i}.txt`),
    );

    useComposerStore.getState().addAttachments(newKey, [oversizedAtt, ...manyAtts]);
    expect(useComposerStore.getState().storageWarning).toBe("cap_exceeded");
    expect(getDraft(useComposerStore.getState(), newKey).attachments).toHaveLength(
      MAX_PERSISTED_ATTACHMENTS_PER_DRAFT,
    );
    expect(readScopedComposerDrafts()?.drafts[newKey]?.attachments).toHaveLength(
      MAX_PERSISTED_ATTACHMENTS_PER_DRAFT - 1,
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

    renderWithClient(<SessionComposer session={session} running={false} />, client, {
      withRouter: true,
    });
    const sendBtn = await screen.findByRole("button", { name: "Send" });

    fireEvent.click(sendBtn);
    await waitFor(() => expect(client.sendMessage).toHaveBeenCalledTimes(1));
    await waitFor(() => {
      const restored = getDraft(useComposerStore.getState(), session.id);
      expect(restored.text).toBe("@README.md retry once");
      expect(restored.attachments).toEqual([att]);
    });
    expect(readScopedComposerDrafts()?.drafts[session.id]?.attachments).toEqual([att]);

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
    expect(readScopedComposerDrafts()?.drafts[session.id]).toBeUndefined();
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
      draftScope: null,
    });

    const baseClient = createMockClient();
    const initialSnap = await baseClient.getSnapshot();
    let bootSeq = 1;
    const subscribeRef: { current: ((msg: unknown) => void) | null } = { current: null };
    const httpLikeClient = {
      ...baseClient,
      kind: "http" as const,
      draftIdentity: httpDraftIdentity(scope.origin),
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

    const status = await baseClient.network.status();
    vi.spyOn(globalThis, "fetch").mockImplementation(async (url) => {
      switch (url) {
        case `${scope.origin}/.well-known/afdesk/environment`:
          return Response.json({
            ok: true,
            schema: 1,
            environmentId: "env-same-datadir",
            instanceId: `boot-inst-${bootSeq}`,
          });
        case `${scope.origin}/api/auth/status`:
          return Response.json({ authenticated: true, mode: "loopback" });
        case `${scope.origin}/api/network`:
          return Response.json({ ...status, remote: false, devices: [] });
        default:
          throw new Error(`Wrong origin or path: ${url}`);
      }
    });

    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const stop = startRealtime(
      httpLikeClient as unknown as Parameters<typeof startRealtime>[0],
      queryClient,
    );

    try {
      await waitFor(() => {
        expect(useConnectionStore.getState().draftScope?.hostEnvironmentId).toBe(
          "env-same-datadir",
        );
      });
      expect(useConnectionStore.getState().draftScope?.accountScope).toBeNull();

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
        expect(httpLikeClient.getSnapshot).toHaveBeenCalledTimes(3);
        expect(useConnectionStore.getState().checkingDrafts).toBe(false);
        expect(queryClient.getQueryData(snapshotKey)).toMatchObject({
          afInboxVersion: { serverId: "ephemeral-server-2", revision: 2 },
        });
        expect(useConnectionStore.getState().draftScope?.hostEnvironmentId).toBe(
          "env-same-datadir",
        );
      });
      expect(useConnectionStore.getState().draftScope?.accountScope).toBeNull();
      expect(useConnectionStore.getState().hostInstanceId).toBe("boot-inst-2");
      expect(getDraft(useComposerStore.getState(), newKey)).toEqual({
        text: "@README.md survives server restart",
        attachments: [att],
      });
      expect(getDraft(useComposerStore.getState(), sessionKey)).toEqual({
        text: "@package.json survives server restart",
        attachments: [att],
      });

      useComposerStore.setState({ drafts: {} });
      hydrateComposerDrafts();
      expect(getDraft(useComposerStore.getState(), newKey)).toEqual({
        text: "@README.md survives server restart",
        attachments: [att],
      });
      expect(getDraft(useComposerStore.getState(), sessionKey)).toEqual({
        text: "@package.json survives server restart",
        attachments: [att],
      });

      useConnectionStore.setState({
        draftScope: { ...scope, hostEnvironmentId: "env-different-datadir", accountScope: null },
      });
      expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
      expect(getDraft(useComposerStore.getState(), newKey)).toEqual({ text: "", attachments: [] });
      expect(getDraft(useComposerStore.getState(), sessionKey)).toEqual({
        text: "",
        attachments: [],
      });

      useConnectionStore.setState({ draftScope: scope });
      useComposerStore.getState().setText(sessionKey, "@secret.md acct-alpha");
      useComposerStore.getState().addAttachments(sessionKey, [att]);
      useConnectionStore.setState({ draftScope: { ...scope, accountScope: "acct-beta" } });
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
    expect(readScopedComposerDrafts()?.drafts[draftKey]?.attachments).toEqual([att]);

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

    useConnectionStore.setState({ auth: "ok", draftScope: scope });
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

    useConnectionStore.setState({ auth: "ok", draftScope: scope });
    useComposerStore.getState().setText(draftKey, "@README.md keep on failed status");
    useComposerStore.getState().addAttachments(draftKey, [att]);
    vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(new Response(null, { status: 500 }));
    await expect(httpAuthApi("http://localhost:4317").status()).rejects.toThrow();
    expect(getDraft(useComposerStore.getState(), draftKey)).toEqual({
      text: "@README.md keep on failed status",
      attachments: [att],
    });

    vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(new Response(null, { status: 401 }));
    await expect(httpAuthApi("http://localhost:4317").status()).rejects.toThrow();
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

  it("keeps auth epoch and in-session draft when /api/network returns 403 from the start, without re-verifying on initial hostInstanceId", async () => {
    const client = createMockClient();
    const snapshot = await client.getSnapshot();
    const key = "s-restricted";
    const staleRaw = sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY);
    expect(staleRaw).toBeNull();
    sessionStorage.setItem(
      COMPOSER_SCOPED_DRAFT_STORAGE_KEY,
      JSON.stringify({
        v: 2,
        ...scope,
        drafts: { [key]: { text: "stale owner draft", attachments: [] } },
        newSessions: {},
      }),
    );
    let onConnChange: ((state: "connecting" | "open" | "closed") => void) | undefined;
    const read = vi.fn(async () => ({
      unknown: true as const,
      instanceId: "boot-a",
      fingerprint: "fp-a",
    }));
    const queryClient = new QueryClient();
    useConnectionStore.setState({ auth: "unknown", draftScope: null, hostInstanceId: null });
    const epochBefore = getComposerDraftAuthEpoch();
    const stop = startRealtime(
      {
        ...client,
        draftIdentity: { origin: scope.origin, read },
        getSnapshot: async () => snapshot,
        onConnectionChange: (listener) => {
          onConnChange = listener;
          listener("open");
          return () => {
            onConnChange = undefined;
          };
        },
      },
      queryClient,
    );
    try {
      await waitFor(() => expect(useConnectionStore.getState().checkingDrafts).toBe(false));
      expect(read).toHaveBeenCalledTimes(1);
      expect(getComposerDraftAuthEpoch()).toBe(epochBefore);
      expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
      expect(getDraft(useComposerStore.getState(), key).text).toBe("");
      expect(useConnectionStore.getState().draftScope).toBeNull();

      useComposerStore.getState().setText(key, "in-session restricted draft");
      recordFailedDraftSend(key, {
        fingerprint: "fp-restricted-msg",
        clientMessageId: "cmid-restricted-1",
        epoch: epochBefore,
      });
      onConnChange?.("closed");
      onConnChange?.("open");
      await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
      await waitFor(() => expect(useConnectionStore.getState().checkingDrafts).toBe(false));
      expect(getComposerDraftAuthEpoch()).toBe(epochBefore);
      expect(getDraft(useComposerStore.getState(), key).text).toBe("in-session restricted draft");
      expect(peekFailedDraftClientMessageId(key, "fp-restricted-msg", epochBefore)).toBe(
        "cmid-restricted-1",
      );
    } finally {
      stop();
      queryClient.clear();
    }
  });

  it("purges drafts and bumps auth epoch when a known device transitions to 403 or when a 403 device sees a different host instance or fingerprint", async () => {
    const client = createMockClient();
    const snapshot = await client.getSnapshot();
    const key = "s-restricted-purge";
    let readResult:
      | { scope: DraftScope; instanceId: string }
      | { unknown: true; instanceId: string; fingerprint: string } = {
      scope,
      instanceId: "boot-a",
    };
    let onConnChange: ((state: "connecting" | "open" | "closed") => void) | undefined;
    const read = vi.fn(async () => readResult);
    const queryClient = new QueryClient();
    useConnectionStore.setState({ auth: "unknown", draftScope: null, hostInstanceId: null });
    const stop = startRealtime(
      {
        ...client,
        draftIdentity: { origin: scope.origin, read },
        getSnapshot: async () => snapshot,
        onConnectionChange: (listener) => {
          onConnChange = listener;
          listener("open");
          return () => {
            onConnChange = undefined;
          };
        },
      },
      queryClient,
    );
    try {
      await waitFor(() => expect(useConnectionStore.getState().draftScope).toEqual(scope));
      useComposerStore.getState().setText(key, "known device secret");
      const epochKnown = getComposerDraftAuthEpoch();

      readResult = { unknown: true, instanceId: "boot-a", fingerprint: "fp-a" };
      onConnChange?.("closed");
      onConnChange?.("open");
      await waitFor(() => expect(getComposerDraftAuthEpoch()).toBeGreaterThan(epochKnown));
      await waitFor(() => expect(useConnectionStore.getState().checkingDrafts).toBe(false));
      expect(useConnectionStore.getState().draftScope).toBeNull();
      expect(getDraft(useComposerStore.getState(), key).text).toBe("");
      expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();

      useComposerStore.getState().setText(key, "fp-a draft");
      const botHandleFpA = useBotDraftStore.getState().issueHandle("bot-fp");
      useBotDraftStore.getState().writeDraft(botHandleFpA, "fp-a bot draft", 1);
      const epochFpA = getComposerDraftAuthEpoch();
      readResult = { unknown: true, instanceId: "boot-a", fingerprint: "fp-b" };
      onConnChange?.("closed");
      onConnChange?.("open");
      await waitFor(() => expect(getComposerDraftAuthEpoch()).toBeGreaterThan(epochFpA));
      await waitFor(() => expect(useConnectionStore.getState().checkingDrafts).toBe(false));
      expect(getDraft(useComposerStore.getState(), key).text).toBe("");
      expect(useBotDraftStore.getState().readDraft(botHandleFpA)).toBeUndefined();
      expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();

      useComposerStore.getState().setText(key, "boot-a draft");
      const epochBootA = getComposerDraftAuthEpoch();
      readResult = { unknown: true, instanceId: "boot-b", fingerprint: "fp-b" };
      useConnectionStore.getState().markHealthy(Date.now(), { instanceId: "boot-b" });
      await waitFor(() => expect(getComposerDraftAuthEpoch()).toBeGreaterThan(epochBootA));
      await waitFor(() => expect(useConnectionStore.getState().checkingDrafts).toBe(false));
      expect(getDraft(useComposerStore.getState(), key).text).toBe("");
      expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
    } finally {
      stop();
      queryClient.clear();
    }
  });

  it.each(["boot-a", "boot-b"])(
    "purges composer, new-session, and 1:1 bot drafts and bumps epoch on 403 -> verified transition (%s)",
    async (nextInstanceId) => {
      const client = createMockClient();
      const snapshot = await client.getSnapshot();
      const key = "s-403-to-verified";
      const projectId = "proj-403-to-verified";
      let readResult:
        | { scope: DraftScope; instanceId: string }
        | { unknown: true; instanceId: string; fingerprint: string }
        | null = {
        unknown: true,
        instanceId: "boot-a",
        fingerprint: "fp-a",
      };
      let onConnChange: ((state: "connecting" | "open" | "closed") => void) | undefined;
      const read = vi.fn(async () => readResult);
      const queryClient = new QueryClient();
      useConnectionStore.setState({ auth: "unknown", draftScope: null, hostInstanceId: null });
      const stop = startRealtime(
        {
          ...client,
          draftIdentity: { origin: scope.origin, read },
          getSnapshot: async () => snapshot,
          onConnectionChange: (listener) => {
            onConnChange = listener;
            listener("open");
            return () => {
              onConnChange = undefined;
            };
          },
        },
        queryClient,
      );
      try {
        await waitFor(() => expect(useConnectionStore.getState().checkingDrafts).toBe(false));
        useComposerStore.getState().setText(key, "restricted-only composer draft");
        useNewSessionStore.getState().setWorkKey(projectId, "issue:403");
        const botHandle = useBotDraftStore.getState().issueHandle("bot-a");
        useBotDraftStore.getState().writeDraft(botHandle, "restricted-only bot draft", 1);
        const epochBefore = getComposerDraftAuthEpoch();
        const botEpochBefore = useBotDraftStore.getState().authEpoch;

        readResult = { scope, instanceId: nextInstanceId };
        if (nextInstanceId !== "boot-a") {
          useConnectionStore.getState().markHealthy(Date.now(), { instanceId: nextInstanceId });
        } else {
          onConnChange?.("closed");
          onConnChange?.("open");
        }
        await waitFor(() => expect(useConnectionStore.getState().draftScope).toEqual(scope));
        expect(getComposerDraftAuthEpoch()).toBeGreaterThan(epochBefore);
        expect(useBotDraftStore.getState().authEpoch).toBeGreaterThan(botEpochBefore);
        expect(getDraft(useComposerStore.getState(), key).text).toBe("");
        expect(useNewSessionStore.getState().drafts[projectId]).toBeUndefined();
        expect(useBotDraftStore.getState().readDraft(botHandle)).toBeUndefined();
        expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
      } finally {
        stop();
        queryClient.clear();
      }
    },
  );

  it("purges drafts and bumps epoch on invalid -> 403 and on startRealtime restart from a known scope to 403", async () => {
    const client = createMockClient();
    const snapshot = await client.getSnapshot();
    const key = "s-invalid-to-403";
    let readResult:
      | { scope: DraftScope; instanceId: string }
      | { unknown: true; instanceId: string; fingerprint: string }
      | null = null;
    let onConnChange: ((state: "connecting" | "open" | "closed") => void) | undefined;
    const read = vi.fn(async () => readResult);
    const queryClient = new QueryClient();
    useConnectionStore.setState({ auth: "unknown", draftScope: null, hostInstanceId: null });
    const stopFirst = startRealtime(
      {
        ...client,
        draftIdentity: { origin: scope.origin, read },
        getSnapshot: async () => snapshot,
        onConnectionChange: (listener) => {
          onConnChange = listener;
          listener("open");
          return () => {
            onConnChange = undefined;
          };
        },
      },
      queryClient,
    );
    try {
      await waitFor(() => expect(useConnectionStore.getState().checkingDrafts).toBe(false));
      useComposerStore.getState().setText(key, "invalid-period draft");
      const botHandleInvalid = useBotDraftStore.getState().issueHandle("bot-invalid");
      useBotDraftStore.getState().writeDraft(botHandleInvalid, "invalid-period bot draft", 1);
      const epochInvalid = getComposerDraftAuthEpoch();

      readResult = { unknown: true, instanceId: "boot-b", fingerprint: "fp-b" };
      onConnChange?.("closed");
      onConnChange?.("open");
      await waitFor(() => expect(getComposerDraftAuthEpoch()).toBeGreaterThan(epochInvalid));
      await waitFor(() => expect(useConnectionStore.getState().checkingDrafts).toBe(false));
      expect(getDraft(useComposerStore.getState(), key).text).toBe("");
      expect(useBotDraftStore.getState().readDraft(botHandleInvalid)).toBeUndefined();
      expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
    } finally {
      stopFirst();
    }

    useConnectionStore.setState({ auth: "ok", draftScope: scope, hostInstanceId: "boot-a" });
    useComposerStore.getState().setText(key, "known-before-restart");
    const epochKnownRestart = getComposerDraftAuthEpoch();
    readResult = { unknown: true, instanceId: "boot-a", fingerprint: "fp-a" };
    const stopSecond = startRealtime(
      {
        ...client,
        draftIdentity: { origin: scope.origin, read },
        getSnapshot: async () => snapshot,
      },
      queryClient,
    );
    try {
      await waitFor(() => expect(getComposerDraftAuthEpoch()).toBeGreaterThan(epochKnownRestart));
      await waitFor(() => expect(useConnectionStore.getState().checkingDrafts).toBe(false));
      expect(getDraft(useComposerStore.getState(), key).text).toBe("");
      expect(sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY)).toBeNull();
    } finally {
      stopSecond();
      queryClient.clear();
    }
  });
});
