import type { Session } from "@codeden/contracts";
import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SessionComposer } from "@/components/composer/composer";
import {
  parseSideChatDraft,
  SIDE_CHAT_NEEDS_REPLY_REASON,
} from "@/components/composer/side-chat-command";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import type { TranscriptState } from "@/lib/transcript/reducer";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useLayoutStore } from "@/stores/layout";
import { useTranscriptsStore } from "@/stores/transcripts";
import { renderWithClient } from "./utils";

function makeSession(overrides: Partial<Session> = {}): Session {
  const now = "2026-11-26T00:00:00.000Z";
  return {
    id: "s-parent",
    projectId: "p-storefront",
    role: "agent",
    parentSessionId: null,
    startedBy: { kind: "user" },
    purpose: "Build checkout",
    workKey: "request:build-checkout",
    scope: { projectId: "p-storefront" },
    progress: null,
    title: "Build checkout",
    provider: "claude",
    model: "opus",
    effort: null,
    autonomy: "supervised",
    status: "idle",
    cwd: "/tmp/repo",
    worktreePath: "/tmp/wt/s-parent",
    branch: "codeden/build-checkout",
    baseBranch: "main",
    issue: null,
    pr: null,
    resumeToken: "tok-1",
    runnerId: "r-1",
    automationRunId: null,
    rootThreadId: "t-parent",
    forkedFrom: null,
    createdAt: now,
    updatedAt: now,
    endedAt: null,
    ...overrides,
  };
}

function makeTranscript(
  sessionId: string,
  turns: Array<{ id: string; status: "running" | "completed" }>,
): TranscriptState {
  const rootThreadId = `t-${sessionId}`;
  const turnMap: TranscriptState["turns"] = {};
  for (const turn of turns) {
    turnMap[turn.id] = {
      id: turn.id,
      threadId: rootThreadId,
      status: turn.status,
      startedAt: "2026-11-26T00:00:00.000Z",
      completedAt: turn.status === "completed" ? "2026-11-26T00:00:05.000Z" : null,
      error: null,
    };
  }
  return {
    sessionId,
    seq: 1,
    rootThreadId,
    threads: {
      [rootThreadId]: {
        id: rootThreadId,
        parentThreadId: null,
        parentItemId: null,
        title: null,
        agentType: null,
        turnIds: turns.map((t) => t.id),
        itemIds: [],
      },
    },
    turns: turnMap,
    items: {},
    usage: null,
    title: null,
    model: null,
    earlierTurns: 0,
    hasMoreTurns: false,
  };
}

beforeEach(() => {
  useComposerStore.setState({ drafts: {} });
  useTranscriptsStore.setState({ byId: {} });
  useLayoutStore.setState({
    sideChat: null,
    rightTab: "diff",
    rightOpen: false,
    rightSheetOpen: false,
  });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("side-chat command parsing and menu helpers", () => {
  it("parses leading /btw and /side drafts and ignores mid-sentence mentions", () => {
    expect(parseSideChatDraft("/btw")).toEqual({ command: "btw", question: "" });
    expect(parseSideChatDraft("/btw What is this hook?")).toEqual({
      command: "btw",
      question: "What is this hook?",
    });
    expect(parseSideChatDraft("/SIDE   line 1\nline 2  ")).toEqual({
      command: "side",
      question: "line 1\nline 2",
    });
    expect(parseSideChatDraft("hello /btw world")).toBeNull();
    expect(parseSideChatDraft(" /btw leading space")).toBeNull();
    expect(parseSideChatDraft("/btwsomething")).toBeNull();
    expect(parseSideChatDraft("/compact")).toBeNull();
  });
});

describe("SessionComposer /btw locked & unlocked UX", () => {
  it("locks /btw and /side before the first completed reply and preserves draft on manual submit", async () => {
    const startSideChat = vi.fn(async () => ({ sessionId: "s-side-1" }));
    const sendMessage = vi.fn(async () => undefined);
    const client: CodeDenClient = {
      ...createMockClient(),
      startSideChat,
      sendMessage,
      listSlashCommands: vi.fn(async () => [
        { name: "compact", description: "Compact conversation", kind: "command" as const },
      ]),
    };

    const parent = makeSession();
    useTranscriptsStore.setState({
      byId: { "s-parent": makeTranscript("s-parent", [{ id: "u1", status: "running" }]) },
    });

    renderWithClient(<SessionComposer session={parent} running />, client);
    const box = screen.getByRole("combobox", { name: "Message" }) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "/" } });

    const listbox = await screen.findByRole("listbox", { name: "Commands & skills" });
    const btwOpt = await within(listbox).findByRole("option", { name: "/btw, command" });
    const sideOpt = within(listbox).getByRole("option", { name: "/side, command" });
    expect(btwOpt.getAttribute("aria-disabled")).toBe("true");
    expect(sideOpt.getAttribute("aria-disabled")).toBe("true");
    expect(btwOpt.textContent).toContain("<question>");
    expect(btwOpt.textContent).toContain(SIDE_CHAT_NEEDS_REPLY_REASON);

    // Selecting a locked item does not insert it.
    fireEvent.mouseDown(btwOpt);
    expect(getDraft(useComposerStore.getState(), "s-parent").text).toBe("/");

    // Manually submitting /btw before first reply refuses non-destructively (keeps draft).
    fireEvent.change(box, { target: { value: "/btw What happened?" } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(startSideChat).not.toHaveBeenCalled();
    expect(sendMessage).not.toHaveBeenCalled();
    expect(getDraft(useComposerStore.getState(), "s-parent").text).toBe("/btw What happened?");
  });

  it("unlocks /btw and /side after the first completed reply (even while streaming), submits side chat, and restores draft on error", async () => {
    const startSideChat = vi.fn(async () => ({ sessionId: "s-side-1" }));
    const sendMessage = vi.fn(async () => undefined);
    const client: CodeDenClient = {
      ...createMockClient(),
      startSideChat,
      sendMessage,
      listSlashCommands: vi.fn(async () => [
        { name: "compact", description: "Compact conversation", kind: "command" as const },
      ]),
    };

    const parent = makeSession();
    useTranscriptsStore.setState({
      byId: {
        "s-parent": makeTranscript("s-parent", [
          { id: "u1", status: "completed" },
          { id: "u2", status: "running" },
        ]),
      },
    });

    useLayoutStore.setState({ shellSessionId: parent.id });
    renderWithClient(<SessionComposer session={parent} running />, client);
    const box = screen.getByRole("combobox", { name: "Message" }) as HTMLTextAreaElement;

    fireEvent.change(box, { target: { value: "/" } });
    const listbox = await screen.findByRole("listbox", { name: "Commands & skills" });
    const btwOpt = await within(listbox).findByRole("option", { name: "/btw, command" });
    await waitFor(() => {
      expect(btwOpt.getAttribute("aria-disabled")).toBeNull();
    });

    fireEvent.change(box, { target: { value: "/btw Why is this slow?" } });
    fireEvent.keyDown(box, { key: "Enter" });

    await waitFor(() => {
      expect(startSideChat).toHaveBeenCalledWith("s-parent", {
        question: "Why is this slow?",
      });
    });
    expect(sendMessage).not.toHaveBeenCalled();
    expect(getDraft(useComposerStore.getState(), "s-parent").text).toBe("");
    expect(useLayoutStore.getState()).toMatchObject({
      sideChat: { parentSessionId: "s-parent", sessionId: "s-side-1" },
      rightTab: "side-chat",
      rightOpen: true,
    });

    startSideChat.mockRejectedValueOnce(new Error("Runner offline"));
    fireEvent.change(box, { target: { value: "/side Retry me" } });
    fireEvent.keyDown(box, { key: "Enter" });

    await waitFor(() => {
      expect(getDraft(useComposerStore.getState(), "s-parent").text).toBe("/side Retry me");
    });
  });
});
