import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import type { BotChatMessageRow } from "@/components/bots/bots-api";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

const bot = (harnessLabel: string, modelLabel: string): BotRosterItem => ({
  botId: "bot-alpha",
  name: "Alpha Bot",
  role: "Research",
  instructionsMd: "",
  originTemplateId: null,
  isPrimary: false,
  status: "idle",
  autonomyLevel: 1,
  soulSha256: "a".repeat(64),
  modelLabel,
  harnessLabel,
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
});

const message = (
  messageId: string,
  role: BotChatMessageRow["role"],
  content: string,
  seq: number,
): BotChatMessageRow => ({
  messageId,
  conversationId: "conv-1",
  botId: "bot-alpha",
  seq,
  pageSeq: String(seq),
  role,
  content,
  contentRevision: 1,
  phase: "done",
  isFinal: true,
  createdAt: Date.UTC(2026, 11, 13, 9, 15, 30),
});

const writeText = vi.fn(async () => undefined);

beforeEach(() => {
  vi.stubGlobal("isSecureContext", true);
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
});

afterEach(() => {
  window.getSelection()?.removeAllRanges();
  writeText.mockClear();
  vi.unstubAllGlobals();
  cleanup();
});

const choose = (row: HTMLElement, name: string) => {
  fireEvent.contextMenu(row);
  fireEvent.click(within(screen.getByRole("menu")).getByRole("menuitem", { name }));
};

const labels = () =>
  within(screen.getByRole("menu"))
    .getAllByRole("menuitem")
    .map((i) => i.textContent);

const select = (node: Node) => {
  const range = document.createRange();
  range.selectNodeContents(node);
  window.getSelection()?.removeAllRanges();
  window.getSelection()?.addRange(range);
};

describe.each([
  ["claude", "claude-sonnet-4-6"],
  ["codex", "gpt-5"],
  ["agy", "gemini-3-pro"],
  ["local-llm", "local-model"],
  ["brand-new-cli", "brand-new-model"],
])("bot message menu with %s", (harness, model) => {
  const open = async () => {
    renderWithClient(
      <BotWorkspace
        bots={[bot(harness, model)]}
        selectedBotId="bot-alpha"
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        onDispatchTicket={() => {}}
        botMessages={[
          message("m1", "user", "Check the release notes", 1),
          message("m2", "assistant", "The notes are ready", 2),
        ]}
      />,
      createMockClient(),
      { withRouter: true },
    );
    return {
      user: await screen.findByTestId("bot-chat-msg-m1"),
      answer: await screen.findByTestId("bot-chat-msg-m2"),
    };
  };

  it("offers the actions this chat already has, in order", async () => {
    const { user, answer } = await open();
    for (const row of [user, answer]) {
      fireEvent.contextMenu(row);
      expect(labels()).toEqual([
        "Copy message",
        "Find in conversation",
        "Open bot settings",
        "Copy bot ID",
      ]);
    }
    choose(answer, "Copy message");
    expect(writeText).toHaveBeenLastCalledWith("The notes are ready");
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("copies only text selected inside the conversation", async () => {
    const { user, answer } = await open();
    select(within(answer).getByText("The notes are ready"));
    fireEvent.contextMenu(user);
    expect(labels()[0]).toBe("Copy selection");
    choose(user, "Copy selection");
    expect(writeText).toHaveBeenLastCalledWith("The notes are ready");
    select(screen.getByTestId("toggle-inspector-btn"));
    fireEvent.contextMenu(user);
    expect(labels()).not.toContain("Copy selection");
  });

  it("opens the existing search and returns to it when it is already open", async () => {
    const { user } = await open();
    choose(user, "Find in conversation");
    const input = await screen.findByRole("searchbox", { name: "Find in conversation" });
    await waitFor(() => expect(document.activeElement).toBe(input));
    fireEvent.change(input, { target: { value: "notes" } });
    expect(screen.getByTestId("bot-message-matches").textContent).toContain("2");
    input.blur();
    choose(user, "Find in conversation");
    expect(document.activeElement).toBe(input);
    expect((input as HTMLInputElement).value).toBe("notes");
  });

  it("keeps the keyboard in the search field when chosen from a found message", async () => {
    const { user, answer } = await open();
    choose(user, "Find in conversation");
    const input = await screen.findByRole("searchbox", { name: "Find in conversation" });
    fireEvent.change(input, { target: { value: "ready" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(document.activeElement).toBe(answer));
    fireEvent.contextMenu(answer);
    fireEvent.keyDown(answer, { key: "ArrowDown" });
    fireEvent.keyDown(answer, { key: "ArrowDown" });
    fireEvent.keyDown(answer, { key: "Enter" });
    expect(document.activeElement).toBe(input);
  });

  it("tells the user when the clipboard refuses", async () => {
    const failed = vi.spyOn(toast, "error");
    writeText.mockRejectedValueOnce(new Error("NotAllowedError"));
    const { answer } = await open();
    choose(answer, "Copy message");
    await waitFor(() => expect(failed).toHaveBeenCalledOnce());
    failed.mockRestore();
  });

  it("opens and closes the existing bot settings", async () => {
    const { user } = await open();
    choose(user, "Open bot settings");
    expect(await screen.findByTestId("bot-inspector")).toBeTruthy();
    expect(document.activeElement).toBe(
      within(screen.getByTestId("bot-inspector")).getByRole("tab", { selected: true }),
    );
    choose(user, "Close bot settings");
    await waitFor(() => expect(screen.queryByTestId("bot-inspector")).toBeNull());
  });
});
