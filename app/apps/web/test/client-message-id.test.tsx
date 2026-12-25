import {
  type MaterialRef,
  RoleMessageResponse,
  SendMessageResponse,
} from "@codeden/contracts";
import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SessionComposer } from "@/components/composer/composer";
import { roleDraftKey, StartComposer } from "@/components/orchestration/role-chat";
import type { CodeDenClient } from "@/lib/api/client";
import { ApiRequestError } from "@/lib/api/http";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import {
  COMPOSER_SCOPED_DRAFT_STORAGE_KEY,
  getDraft,
  purgePersistedComposerDrafts,
  useComposerStore,
} from "@/stores/composer";
import { clearScopedComposerDraftStorage } from "@/stores/composer-draft-storage";
import { type DraftScope, useConnectionStore } from "@/stores/connection";
import { sessionComments, useDiffReviewStore } from "@/stores/diff-review";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const scope: DraftScope = {
  origin: "http://localhost:4317",
  hostEnvironmentId: "env-cmid-test",
  accountScope: "acct-alpha",
  deviceId: null,
};

beforeEach(() => {
  useLocaleStore.getState().setLanguage("en");
  useConnectionStore.setState({
    auth: "ok",
    socket: "open",
    disconnected: false,
    hostMode: "normal",
    checkingDrafts: false,
    draftScope: scope,
  });
});

afterEach(() => {
  cleanup();
  purgePersistedComposerDrafts();
  useDiffReviewStore.setState({ comments: {}, sending: {} });
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("clientMessageId on web message sends", () => {
  it("attaches clientMessageId on session and role HTTP routes", async () => {
    const calls: { method: string; url: string; body: Record<string, unknown> }[] = [];
    let roleAttempt = 0;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        const body = init?.body ? (JSON.parse(String(init.body)) as Record<string, unknown>) : {};
        calls.push({ method: init?.method ?? "GET", url, body });
        if (url.includes("/orchestration/")) {
          roleAttempt += 1;
          const payload =
            roleAttempt === 3
              ? { ok: true, duplicate: true, sessionId: "s-role", status: "completed" }
              : { sessionId: "s-role", status: "sent" };
          return new Response(JSON.stringify(payload), { status: 200 });
        }
        return new Response(JSON.stringify({ status: "sent" }), { status: 200 });
      }),
    );

    const client = createHttpClient("http://127.0.0.1:4318");
    const materialRef: MaterialRef = {
      id: "mat-1",
      projectId: "p-1",
      sha256: "a".repeat(64),
      kind: "document",
    };

    await client.sendMessage("s-plain", { text: "hello" }, "send");
    await client.sendMessage("s-retry", { text: "retry me" }, "queue", {
      clientMessageId: "fixed-session-id",
      materialRef,
    });
    await client.orchestration.send("orchestrator", null, { text: "home msg" });
    await client.orchestration.send("pm", "p-1", { text: "pm retry" }, "steer", {
      clientMessageId: "fixed-pm-id",
    });
    const duplicate = await client.orchestration.send("pm", "p-1", { text: "pm retry" }, "queue", {
      clientMessageId: "fixed-pm-id",
    });

    expect(duplicate).toEqual({ sessionId: "s-role", duplicate: true, status: "completed" });
    for (const status of ["completed", "failed", "interrupted", "starting"] as const) {
      expect(
        RoleMessageResponse.parse({ ok: true, duplicate: true, sessionId: "s-role", status }),
      ).toEqual({ sessionId: "s-role", duplicate: true, status });
      expect(SendMessageResponse.parse({ ok: true, duplicate: true, status })).toEqual({
        duplicate: true,
        status,
      });
    }

    expect(calls).toHaveLength(5);
    expect(calls[0]?.url).toBe("http://127.0.0.1:4318/api/sessions/s-plain/messages");
    expect(calls[0]?.body.clientMessageId).toEqual(expect.stringMatching(/^[a-f0-9]{32}$/));

    expect(calls[1]?.url).toBe("http://127.0.0.1:4318/api/sessions/s-retry/messages");
    expect(calls[1]?.body).toEqual({
      input: { text: "retry me" },
      whenBusy: "queue",
      clientMessageId: "fixed-session-id",
      materialRef,
    });

    expect(calls[2]?.url).toBe("http://127.0.0.1:4318/api/orchestration/orchestrator/messages");
    expect(calls[2]?.body.clientMessageId).toEqual(expect.stringMatching(/^[a-f0-9]{32}$/));

    expect(calls[3]?.url).toBe("http://127.0.0.1:4318/api/orchestration/projects/p-1/pm/messages");
    expect(calls[3]?.body).toEqual({
      input: { text: "pm retry" },
      whenBusy: "steer",
      clientMessageId: "fixed-pm-id",
    });
  });

  it("reuses clientMessageId on retry and rotates after edit, conflict, or 401", async () => {
    const session = makeSession({
      id: "s-retry-draft",
      role: "agent",
      status: "idle",
      provider: "local-llm-x",
      purpose: "Retry test",
      workKey: "test:retry-draft",
    });
    const base = createMockClient();
    const sendMessage = vi
      .fn<CodeDenClient["sendMessage"]>()
      .mockRejectedValueOnce(new ApiRequestError(0, "network", "Can't reach the AgentFlow server"))
      .mockRejectedValueOnce(
        new ApiRequestError(409, "idempotency_key_conflict", "Different payload"),
      )
      .mockResolvedValueOnce(undefined)
      .mockRejectedValueOnce(new ApiRequestError(0, "network", "Can't reach the AgentFlow server"))
      .mockResolvedValueOnce(undefined);
    const client: CodeDenClient = { ...base, sendMessage };

    const view = renderWithClient(<SessionComposer session={session} running={false} />, client, {
      withRouter: true,
    });
    const textarea = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
    const sendButton = () => screen.getByRole("button", { name: "Send" }) as HTMLButtonElement;

    fireEvent.change(textarea, { target: { value: "deploy check" } });
    fireEvent.click(sendButton());
    await waitFor(() => expect(sendMessage).toHaveBeenCalledTimes(1));
    await waitFor(() => {
      expect(getDraft(useComposerStore.getState(), session.id).text).toBe("deploy check");
      expect(sendButton().disabled).toBe(false);
    });

    const persisted = sessionStorage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY) ?? "";
    const firstId = sendMessage.mock.calls[0]?.[3]?.clientMessageId;
    expect(firstId).toEqual(expect.stringMatching(/^[a-f0-9]{32}$/));
    expect(persisted).not.toContain(firstId ?? "");

    fireEvent.click(sendButton());
    await waitFor(() => expect(sendMessage).toHaveBeenCalledTimes(2));
    expect(sendMessage.mock.calls[1]?.[3]?.clientMessageId).toBe(firstId);
    await waitFor(() => {
      expect(getDraft(useComposerStore.getState(), session.id).text).toBe("deploy check");
      expect(sendButton().disabled).toBe(false);
    });

    fireEvent.click(sendButton());
    await waitFor(() => expect(sendMessage).toHaveBeenCalledTimes(3));
    const afterConflictId = sendMessage.mock.calls[2]?.[3]?.clientMessageId;
    expect(afterConflictId).toEqual(expect.stringMatching(/^[a-f0-9]{32}$/));
    expect(afterConflictId).not.toBe(firstId);
    await waitFor(() => expect(getDraft(useComposerStore.getState(), session.id).text).toBe(""));

    fireEvent.change(textarea, { target: { value: "deploy check" } });
    fireEvent.click(sendButton());
    await waitFor(() => expect(sendMessage).toHaveBeenCalledTimes(4));
    const afterSuccessId = sendMessage.mock.calls[3]?.[3]?.clientMessageId;
    expect(afterSuccessId).not.toBe(afterConflictId);
    await waitFor(() => {
      expect(getDraft(useComposerStore.getState(), session.id).text).toBe("deploy check");
      expect(sendButton().disabled).toBe(false);
    });

    fireEvent.change(textarea, { target: { value: "deploy check edited" } });
    fireEvent.change(textarea, { target: { value: "deploy check" } });
    fireEvent.click(sendButton());
    await waitFor(() => expect(sendMessage).toHaveBeenCalledTimes(5));
    const afterEditId = sendMessage.mock.calls[4]?.[3]?.clientMessageId;
    expect(afterEditId).not.toBe(afterSuccessId);
    await waitFor(() => expect(getDraft(useComposerStore.getState(), session.id).text).toBe(""));

    view.unmount();
    const materialRef: MaterialRef = {
      id: "mat-auth",
      projectId: "p-1",
      sha256: "b".repeat(64),
      kind: "document",
    };
    const sendWith401 = vi
      .fn<CodeDenClient["sendMessage"]>()
      .mockRejectedValueOnce(new ApiRequestError(401, "unauthorized", "Expired"))
      .mockResolvedValueOnce(undefined);
    renderWithClient(
      <SessionComposer session={session} running={false} materialRef={materialRef} />,
      { ...base, sendMessage: sendWith401 },
      { withRouter: true },
    );
    const authBox = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
    fireEvent.change(authBox, { target: { value: "keep draft on 401" } });
    fireEvent.click(sendButton());
    await waitFor(() => expect(sendWith401).toHaveBeenCalledTimes(1));
    await waitFor(() => {
      expect(getDraft(useComposerStore.getState(), session.id).text).toBe("keep draft on 401");
      expect(sendButton().disabled).toBe(false);
    });
    const failed401Id = sendWith401.mock.calls[0]?.[3]?.clientMessageId;
    fireEvent.click(sendButton());
    await waitFor(() => expect(sendWith401).toHaveBeenCalledTimes(2));
    expect(sendWith401.mock.calls[1]?.[3]?.clientMessageId).not.toBe(failed401Id);
  });

  it("handles duplicate completed replies and auth resets on PM and diff reviews", async () => {
    const base = createMockClient();
    const sentBodies: Record<string, unknown>[] = [];
    let attempt = 0;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (_url: string, init?: RequestInit) => {
        attempt += 1;
        const parsed = init?.body ? (JSON.parse(String(init.body)) as Record<string, unknown>) : {};
        sentBodies.push(parsed);
        if (attempt === 1) {
          throw new TypeError("network lost");
        }
        const payload =
          attempt === 2
            ? { ok: true, duplicate: true, sessionId: "s-pm-1", status: "completed" }
            : { sessionId: "s-pm-1", status: "running" };
        return new Response(JSON.stringify(payload), { status: 200 });
      }),
    );
    const httpClient = createHttpClient("http://127.0.0.1:4318");
    const client: CodeDenClient = {
      ...base,
      orchestration: { ...base.orchestration, send: httpClient.orchestration.send },
    };
    const key = roleDraftKey("pm", "p-storefront");
    useComposerStore.getState().setText(key, "plan milestone");

    renderWithClient(<StartComposer kind="pm" projectId="p-storefront" />, client, {
      withRouter: true,
    });
    const sendButton = () => screen.getByRole("button", { name: "Send" }) as HTMLButtonElement;

    await waitFor(() => expect(sendButton().disabled).toBe(false));
    fireEvent.click(sendButton());
    await waitFor(() => expect(sentBodies).toHaveLength(1));
    await waitFor(() => {
      expect(getDraft(useComposerStore.getState(), key).text).toBe("plan milestone");
      expect(sendButton().disabled).toBe(false);
    });

    fireEvent.click(sendButton());
    await waitFor(() => expect(sentBodies).toHaveLength(2));
    const pmFirstId = sentBodies[0]?.clientMessageId;
    expect(pmFirstId).toEqual(expect.stringMatching(/^[a-f0-9]{32}$/));
    expect(sentBodies[1]?.clientMessageId).toBe(pmFirstId);
    await waitFor(() => expect(getDraft(useComposerStore.getState(), key).text).toBe(""));

    useComposerStore.getState().setText(key, "plan milestone");
    await waitFor(() => expect(sendButton().disabled).toBe(false));
    fireEvent.click(sendButton());
    await waitFor(() => expect(sentBodies).toHaveLength(3));
    expect(sentBodies[2]?.clientMessageId).not.toBe(pmFirstId);

    const store = useDiffReviewStore.getState();
    store.start("s-diff", {
      path: "src/a.ts",
      scopeKey: "session",
      range: { start: 1, side: "additions", end: 1, endSide: "additions" },
      quote: ["+line 1"],
    });
    const commentId = sessionComments(useDiffReviewStore.getState(), "s-diff")[0]?.id ?? "";
    store.setDraft("s-diff", commentId, "Check retry key");
    store.save("s-diff", commentId);

    const ids: string[] = [];
    const deliver = vi
      .fn<(text: string, clientMessageId: string) => Promise<void>>()
      .mockImplementationOnce(async (_text, id) => {
        ids.push(id);
        throw new ApiRequestError(0, "network", "lost response");
      })
      .mockImplementationOnce(async (_text, id) => {
        ids.push(id);
        throw new ApiRequestError(401, "unauthorized", "Expired");
      })
      .mockImplementationOnce(async (_text, id) => {
        ids.push(id);
        throw new ApiRequestError(0, "network", "lost response again");
      })
      .mockImplementationOnce(async (_text, id) => {
        ids.push(id);
      });

    await expect(store.sendReview("s-diff", deliver)).rejects.toThrow("lost response");
    await expect(store.sendReview("s-diff", deliver)).rejects.toThrow("Expired");
    expect(ids[1]).toBe(ids[0]);

    await expect(store.sendReview("s-diff", deliver)).rejects.toThrow("lost response again");
    expect(ids[2]).not.toBe(ids[1]);

    act(() => clearScopedComposerDraftStorage());
    await expect(store.sendReview("s-diff", deliver)).resolves.toBe("sent");
    expect(ids[3]).not.toBe(ids[2]);
  });
});
