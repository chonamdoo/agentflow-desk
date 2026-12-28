import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { RoleChat, roleDraftKey, useRoleSession } from "@/components/orchestration/role-chat";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

/** Browser speech recognition, installed before the voice engines load (they look it up once). */
const speech = vi.hoisted(() => {
  const state: { last: FakeRecognition | null } = { last: null };
  class FakeRecognition {
    lang = "";
    continuous = false;
    interimResults = false;
    onresult: ((e: unknown) => void) | null = null;
    onerror: ((e: unknown) => void) | null = null;
    onend: (() => void) | null = null;
    start() {
      state.last = this;
    }
    stop() {
      this.onend?.();
    }
  }
  Object.assign(window, { SpeechRecognition: FakeRecognition });
  return state;
});

const PNG_B64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
const pastedImage = {
  type: "image",
  mediaType: "image/png",
  name: "image.png",
  source: { type: "base64", data: PNG_B64 },
};

type Send = CodeDenClient["orchestration"]["send"];

/**
 * The mock client on a fresh install: no orchestrator or PM session yet, so the first message
 * starts them. Dictation uses the browser engine in Afrikaans.
 */
function freshInstall(send: Send = vi.fn<Send>()): CodeDenClient {
  const client = createMockClient();
  return {
    ...client,
    getSnapshot: async () => {
      const s = await client.getSnapshot();
      s.settings.voice.dictation.engine = "browser";
      s.settings.voice.dictation.language = "af-ZA";
      return {
        ...s,
        sessions: s.sessions.filter((x) => x.role === "agent"),
        roleSessions: { orchestrator: null, pms: {} },
      };
    },
    orchestration: { ...client.orchestration, send },
  };
}

const sent = () =>
  vi.fn<Send>(async (role) => ({ sessionId: `s-${role}`, status: "sent" as const }));

/** Paste an image file into the composer the way the clipboard does. */
function pasteImage(target: HTMLElement) {
  const bytes = Uint8Array.from(atob(PNG_B64), (c) => c.charCodeAt(0));
  const file = new File([bytes], "image.png", { type: "image/png" });
  fireEvent.paste(target, { clipboardData: { files: [file] } });
}

beforeEach(() => {
  useComposerStore.setState({ drafts: {} });
  useLocaleStore.setState({ language: "en" });
  speech.last = null;
});

function PickedPm({ projectId }: { projectId: string }) {
  return <p>picked {useRoleSession("pm", projectId)?.id}</p>;
}

describe("the PM chat picked when the server names none", () => {
  const day = (n: number) => `2026-12-0${n}T00:00:00.000Z`;

  it.each([
    ["the newest created chat", { createdAt: day(2), updatedAt: day(3) }, day(4), "s-pm-a"],
    ["the larger id at the same time", { createdAt: day(1), updatedAt: day(4) }, day(3), "s-pm-b"],
  ])("is %s, not the last updated one", async (_, a, updatedAtOfB, expected) => {
    const base = createMockClient();
    const snapshot = await base.getSnapshot();
    const template = snapshot.sessions.find((x) => x.role === "pm" && x.projectId);
    const projectId = template?.projectId;
    if (!template || !projectId) throw new Error("expected a mock PM session");
    const open = { ...template, archivedAt: null };
    const chatA = { ...open, id: "s-pm-a", ...a };
    const chatB = { ...open, id: "s-pm-b", createdAt: day(1), updatedAt: updatedAtOfB };

    renderWithClient(<PickedPm projectId={projectId} />, {
      ...base,
      getSnapshot: async () => ({
        ...snapshot,
        sessions: [chatB, chatA],
        roleSessions: { orchestrator: null, pms: {} },
      }),
    });

    expect(await screen.findByText(`picked ${expected}`)).toBeTruthy();
  });
});

describe("RoleChat before the role session exists", () => {
  it("sends a suggestion's text and a pasted image together as the PM's first message", async () => {
    const send = sent();
    renderWithClient(
      <RoleChat kind="pm" projectId="p-storefront" empty={() => null} />,
      freshInstall(send),
    );
    // Suggestion chips in the empty state write to the role draft key.
    act(() =>
      useComposerStore
        .getState()
        .setText(roleDraftKey("pm", "p-storefront"), "What is in this screenshot?"),
    );
    pasteImage(screen.getByRole("textbox", { name: "Message" }));
    await screen.findByRole("button", { name: "Remove image 1, image.png" });

    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(send).toHaveBeenCalledTimes(1));
    expect(send).toHaveBeenCalledWith(
      "pm",
      "p-storefront",
      {
        text: "What is in this screenshot?[Image #1]",
        attachments: [pastedImage],
      },
      "queue",
      { clientMessageId: expect.any(String) },
    );
    expect(getDraft(useComposerStore.getState(), roleDraftKey("pm", "p-storefront"))).toEqual({
      text: "",
      attachments: [],
    });
  });
});
