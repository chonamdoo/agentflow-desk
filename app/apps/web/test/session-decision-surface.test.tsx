import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { AssistantMessageItem } from "@codeden/contracts";
import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AssistantMessage } from "@/components/thread/messages";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

afterEach(() => {
  useConnectionStore.setState({ auth: "unknown", disconnected: false });
  cleanup();
});

type Rec = Record<string, unknown>;

const fixture = JSON.parse(
  readFileSync(
    resolve(
      import.meta.dirname,
      "../../../../design/fixtures/decision-cards/core-a2ui/01-grounding-choice-list.json",
    ),
    "utf8",
  ),
) as {
  assistantText: string;
  expected: { genuiBlocks: Array<{ fenceIndex: number; block: Rec; a2ui: Rec }> };
};

const clone = <T,>(value: T): T => JSON.parse(JSON.stringify(value)) as T;
const first = () =>
  clone(fixture.expected.genuiBlocks[0] as (typeof fixture.expected.genuiBlocks)[0]);

function wire(overrides: { block?: Rec; a2ui?: Rec | null } = {}) {
  const base = first();
  const entry: Rec = {
    blockId: "it-1:0",
    fenceIndex: base.fenceIndex,
    block: overrides.block ?? base.block,
  };
  if (overrides.a2ui !== null)
    entry.a2ui = { surfaceId: "it-1:0", ...(overrides.a2ui ?? base.a2ui) };
  return [entry];
}

function item(genuiBlocks: unknown, text: string = fixture.assistantText) {
  return AssistantMessageItem.parse({
    id: "it-1",
    status: "completed",
    kind: "assistant_message",
    text,
    genuiBlocks,
  });
}

function mount(
  genuiBlocks: unknown,
  opts: { current?: boolean; sendMessage?: () => Promise<void>; text?: string } = {},
) {
  const sendMessage = vi.fn<CodeDenClient["sendMessage"]>(opts.sendMessage ?? (async () => {}));
  const client = { ...createMockClient(), sendMessage };
  renderWithClient(
    <AssistantMessage
      item={item(genuiBlocks, opts.text)}
      streaming={false}
      sessionId="s-1"
      current={opts.current ?? true}
    />,
    client,
  );
  return { sendMessage, surface: screen.getByTestId("session-inline-decision") };
}

const confirmOf = (surface: HTMLElement) =>
  within(surface).getByRole("button", { name: "선택" }) as HTMLButtonElement;

describe("session inline decision surface from core genuiBlocks", () => {
  it("draws check boxes as check boxes and sends each one as yes or no", async () => {
    const { sendMessage, surface } = mount([
      {
        blockId: "it-1:0",
        fenceIndex: 0,
        block: {
          kind: "form",
          title: "준비한 것",
          fields: [
            { id: "place", label: "장소 예약", type: "checkbox", defaultValue: true },
            { id: "notice", label: "안내문", type: "Boolean" },
            { id: "food", label: "다과", type: "checkbox", required: true },
            { id: "count", label: "몇 명이 오나요" },
          ],
        },
      },
    ]);
    const boxes = within(surface).getAllByRole("checkbox") as HTMLInputElement[];
    expect(boxes.map((box) => box.checked)).toEqual([true, false, false]);
    fireEvent.click(within(surface).getByRole("checkbox", { name: "안내문" }));
    fireEvent.change(within(surface).getByRole("textbox"), { target: { value: "12명" } });
    fireEvent.click(within(surface).getByRole("button", { name: /보내기|제출/ }));
    await waitFor(() =>
      expect(sendMessage).toHaveBeenCalledWith(
        "s-1",
        { text: "준비한 것\n장소 예약: 예\n안내문: 예\n다과: 아니요\n몇 명이 오나요: 12명" },
        "send",
        { clientMessageId: expect.any(String) },
      ),
    );
  });

  it("sends exactly the text it displays for an id-only option stored with the canonical id as title", async () => {
    const block = {
      kind: "choice_list",
      title: "순서",
      content: { options: [{ id: "only-id", title: "only-id" }] },
    };
    const { sendMessage, surface } = mount(wire({ block, a2ui: null }));
    const option = within(surface).getByRole("button", { name: "only-id" });
    const shown = option.textContent ?? "";
    fireEvent.click(option);
    fireEvent.click(confirmOf(surface));
    await waitFor(() =>
      expect(sendMessage).toHaveBeenCalledWith("s-1", { text: shown }, "send", {
        clientMessageId: expect.any(String),
      }),
    );
  });

  it("is read-only when the item is not the current assistant turn", () => {
    const { sendMessage, surface } = mount(wire(), { current: false });
    const option = within(surface).getByRole("button", { name: /안 A/ }) as HTMLButtonElement;
    expect(option.disabled).toBe(true);
    fireEvent.click(option);
    expect(confirmOf(surface).disabled).toBe(true);
    expect(sendMessage).not.toHaveBeenCalled();
  });

  it("sends once while the first send is pending and allows a retry after a failure", async () => {
    let release: (() => void) | undefined;
    let fail = true;
    const { sendMessage, surface } = mount(wire(), {
      sendMessage: () =>
        new Promise<void>((resolveSend, rejectSend) => {
          release = () => (fail ? rejectSend(new Error("offline")) : resolveSend());
        }),
    });
    fireEvent.click(within(surface).getByRole("button", { name: /안 A/ }));
    fireEvent.click(confirmOf(surface));
    fireEvent.click(confirmOf(surface));
    await waitFor(() => expect(sendMessage).toHaveBeenCalledTimes(1));
    release?.();
    await waitFor(() => expect(surface.textContent).toContain("전송하지 못했습니다"));
    fail = false;
    fireEvent.click(within(surface).getByRole("button", { name: /안 A/ }));
    fireEvent.click(confirmOf(surface));
    await waitFor(() => expect(sendMessage).toHaveBeenCalledTimes(2));
    expect(sendMessage.mock.calls[1]?.[3]?.clientMessageId).toBe(
      sendMessage.mock.calls[0]?.[3]?.clientMessageId,
    );
    release?.();
    await waitFor(() => expect(surface.textContent).toContain("전송됨"));
  });

  it("is read-only while the session is working", async () => {
    const base = createMockClient();
    const snapshot = await base.getSnapshot();
    const template = snapshot.sessions[0] as (typeof snapshot.sessions)[0];
    const working = { ...template, id: "s-1", status: "running" as const, archivedAt: undefined };
    const client = {
      ...base,
      getSnapshot: async () => ({ ...snapshot, sessions: [working] }),
    };
    renderWithClient(
      <AssistantMessage item={item(wire())} streaming={false} sessionId="s-1" current />,
      client,
    );
    const surface = screen.getByTestId("session-inline-decision");
    const option = within(surface).getByRole("button", { name: /안 A/ }) as HTMLButtonElement;
    await waitFor(() => expect(option.disabled).toBe(true));
  });

  it("renders session toggle_group strictly read-only and non-mutating", () => {
    const toggleSurface: Rec = {
      version: "1.0",
      surfaceId: "it-1:0",
      catalogId: "agentflow.a2ui.v1",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["t0", "cb0"] },
        { id: "t0", component: "Text", text: "체크리스트" },
        { id: "cb0", component: "CheckBox", label: "사전 점검", value: { "@path": "/checked" } },
      ],
      dataModel: { checked: false },
    };
    const blocks = [
      { blockId: "it-1:0", fenceIndex: 0, a2ui: toggleSurface, block: toggleSurface },
    ];
    const { sendMessage, surface } = mount(blocks, {
      text: '<a2ui>\n$/checked = false\nroot = Card(Column([Text("체크리스트"), CheckBox("사전 점검", $/checked)]))\n</a2ui>',
      current: true,
    });
    const frame = surface.querySelector('[data-slot="genui-frame"]') as HTMLElement;
    expect(frame.getAttribute("data-readonly")).toBe("true");
    const toggle = within(surface).getByRole("switch", { name: "사전 점검" }) as HTMLButtonElement;
    expect(toggle.disabled).toBe(true);
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    expect(sendMessage).not.toHaveBeenCalled();
  });

  it("locks Express surfaces read-only on historical replay, unauthorized auth, and disconnected state", () => {
    const expressChoiceSurface: Rec = {
      version: "1.0",
      surfaceId: "it-1:0",
      catalogId: "agentflow.a2ui.v1",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["t0", "cp0", "btn0"] },
        { id: "t0", component: "Text", text: "배포 방식" },
        {
          id: "cp0",
          component: "ChoicePicker",
          options: [{ id: "canary", label: "카나리" }],
          value: { "@path": "/selected" },
        },
        {
          id: "btn0",
          component: "Button",
          child: "btn0_lbl",
          action: { event: { name: "choice.submit" } },
        },
        { id: "btn0_lbl", component: "Text", text: "계속" },
      ],
      dataModel: { selected: "canary" },
    };
    const blocks = [
      { blockId: "it-1:0", fenceIndex: 0, a2ui: expressChoiceSurface, block: expressChoiceSurface },
    ];
    const expressText =
      '<a2ui>\n$/selected = "canary"\nroot = Card(Column([Text("배포 방식"), ChoicePicker([{ id: "canary", label: "카나리" }], $/selected), Button(Text("계속"), action=Event("next"))]))\n</a2ui>';

    const hist = mount(blocks, { text: expressText, current: false });
    const histFrame = hist.surface.querySelector('[data-slot="genui-frame"]') as HTMLElement;
    expect(histFrame.getAttribute("data-readonly")).toBe("true");
    const histConfirm = within(hist.surface).getByRole("button", {
      name: "계속",
    }) as HTMLButtonElement;
    expect(histConfirm.disabled).toBe(true);
    fireEvent.click(histConfirm);
    expect(hist.sendMessage).not.toHaveBeenCalled();
    cleanup();

    useConnectionStore.setState({ auth: "unauthorized" });
    const unauth = mount(blocks, { text: expressText, current: true });
    const unauthFrame = unauth.surface.querySelector('[data-slot="genui-frame"]') as HTMLElement;
    expect(unauthFrame.getAttribute("data-readonly")).toBe("true");
    const unauthConfirm = within(unauth.surface).getByRole("button", {
      name: "계속",
    }) as HTMLButtonElement;
    expect(unauthConfirm.disabled).toBe(true);
    fireEvent.click(unauthConfirm);
    expect(unauth.sendMessage).not.toHaveBeenCalled();
    cleanup();

    useConnectionStore.setState({ auth: "ok", disconnected: true });
    const offline = mount(blocks, { text: expressText, current: true });
    const offlineFrame = offline.surface.querySelector('[data-slot="genui-frame"]') as HTMLElement;
    expect(offlineFrame.getAttribute("data-readonly")).toBe("true");
    const offlineConfirm = within(offline.surface).getByRole("button", {
      name: "계속",
    }) as HTMLButtonElement;
    expect(offlineConfirm.disabled).toBe(true);
    fireEvent.click(offlineConfirm);
    expect(offline.sendMessage).not.toHaveBeenCalled();
  });
});
