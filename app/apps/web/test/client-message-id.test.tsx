import type { MaterialRef } from "@codeden/contracts";
import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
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
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        const body = init?.body ? (JSON.parse(String(init.body)) as Record<string, unknown>) : {};
        calls.push({ method: init?.method ?? "GET", url, body });
        const payload = url.includes("/orchestration/")
          ? { sessionId: "s-role", status: "sent" }
          : { status: "sent" };
        return new Response(JSON.stringify(payload), { status: 200 });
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

    expect(calls).toHaveLength(4);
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

  it("reuses clientMessageId on retry and rotates after edit, conflict, or success", async () => {
    const session = makeSession({ id: "s-retry-draft", role: "agent", status: "idle" });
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

    renderWithClient(<SessionComposer session={session} running={false} />, client, {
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
  });

  it("reuses clientMessageId on failed PM StartComposer and diff review retries", async () => {
    const base = createMockClient();
    const orchSend = vi
      .fn<CodeDenClient["orchestration"]["send"]>()
      .mockRejectedValueOnce(new ApiRequestError(0, "network", "lost response"))
      .mockResolvedValueOnce({ sessionId: "s-pm-1", status: "sent" })
      .mockResolvedValueOnce({ sessionId: "s-pm-1", status: "sent" });
    const client: CodeDenClient = {
      ...base,
      orchestration: { ...base.orchestration, send: orchSend },
    };
    const key = roleDraftKey("pm", "p-storefront");
    useComposerStore.getState().setText(key, "plan milestone");

    renderWithClient(<StartComposer kind="pm" projectId="p-storefront" />, client, {
      withRouter: true,
    });
    const sendButton = () => screen.getByRole("button", { name: "Send" }) as HTMLButtonElement;

    await waitFor(() => expect(sendButton().disabled).toBe(false));
    fireEvent.click(sendButton());
    await waitFor(() => expect(orchSend).toHaveBeenCalledTimes(1));
    await waitFor(() => {
      expect(getDraft(useComposerStore.getState(), key).text).toBe("plan milestone");
      expect(sendButton().disabled).toBe(false);
    });

    fireEvent.click(sendButton());
    await waitFor(() => expect(orchSend).toHaveBeenCalledTimes(2));
    const pmFirstId = orchSend.mock.calls[0]?.[4]?.clientMessageId;
    expect(pmFirstId).toEqual(expect.stringMatching(/^[a-f0-9]{32}$/));
    expect(orchSend.mock.calls[1]?.[4]?.clientMessageId).toBe(pmFirstId);

    await waitFor(() => expect(getDraft(useComposerStore.getState(), key).text).toBe(""));
    useComposerStore.getState().setText(key, "plan milestone");
    await waitFor(() => expect(sendButton().disabled).toBe(false));
    fireEvent.click(sendButton());
    await waitFor(() => expect(orchSend).toHaveBeenCalledTimes(3));
    expect(orchSend.mock.calls[2]?.[4]?.clientMessageId).not.toBe(pmFirstId);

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
    const failOnce = vi
      .fn<(text: string, clientMessageId: string) => Promise<void>>()
      .mockImplementationOnce(async (_text, id) => {
        ids.push(id);
        throw new ApiRequestError(0, "network", "lost response");
      })
      .mockImplementationOnce(async (_text, id) => {
        ids.push(id);
        throw new ApiRequestError(0, "network", "lost response again");
      })
      .mockImplementationOnce(async (_text, id) => {
        ids.push(id);
      });

    await expect(store.sendReview("s-diff", failOnce)).rejects.toThrow("lost response");
    await expect(store.sendReview("s-diff", failOnce)).rejects.toThrow("lost response again");
    expect(ids[1]).toBe(ids[0]);

    store.edit("s-diff", commentId);
    store.setDraft("s-diff", commentId, "Check edited retry key");
    store.save("s-diff", commentId);
    await expect(store.sendReview("s-diff", failOnce)).resolves.toBe("sent");
    expect(ids[2]).not.toBe(ids[1]);
  });
});
