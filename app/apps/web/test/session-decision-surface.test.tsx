import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { AssistantMessageItem } from "@codeden/contracts";
import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AssistantMessage } from "@/components/thread/messages";
import {
  renderableDecisionEntries,
  stripRenderedA2UiFences,
} from "@/components/thread/session-decision-surface";
import { hasChoiceOptions } from "@/components/ui/core-choice-surface";
import { createMockClient } from "@/lib/api/mock";
import { useComposerStore } from "@/stores/composer";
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
  opts: { current?: boolean; sendMessage?: () => Promise<undefined>; text?: string } = {},
) {
  const sendMessage = vi.fn(opts.sendMessage ?? (async () => undefined));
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
  it("evaluates the confirm button, heading and recommendation from the A2UI surface and sends the option name", async () => {
    const { sendMessage, surface } = mount(wire());
    expect(surface.textContent).toContain("[미확인]");
    expect(surface.textContent).toContain("(파일 없음)");
    expect(surface.textContent).toContain("(줄 범위 밖)");
    expect(surface.textContent).toContain("영향 범위: lib.rs 한 곳");
    expect(surface.textContent).toContain("추천: 안 A — 범위가 작다");
    const confirm = confirmOf(surface);
    expect(confirm.disabled).toBe(true);
    fireEvent.click(within(surface).getByRole("button", { name: /안 A/ }));
    expect(confirm.disabled).toBe(false);
    fireEvent.click(confirm);
    await waitFor(() => expect(sendMessage).toHaveBeenCalledWith("s-1", { text: "안 A" }, "send"));
    await waitFor(() => expect(surface.textContent).toContain("전송됨"));
    expect(confirmOf(surface).disabled).toBe(true);
  });

  it("moves to the chat box without sending when the reader wants to write the answer", () => {
    const { sendMessage, surface } = mount(wire());
    fireEvent.click(within(surface).getByRole("button", { name: "직접 쓸게요" }));
    expect(useComposerStore.getState().pendingFocus?.draftKey).toBe("s-1");
    expect(sendMessage).not.toHaveBeenCalled();
    cleanup();
    const past = mount(wire(), { current: false }).surface;
    expect(within(past).queryByRole("button", { name: "직접 쓸게요" })).toBeNull();
  });

  it("offers the same way out on a choice card written in Express", () => {
    const surfaceOf = (): Rec => ({
      version: "1.0",
      surfaceId: "it-1:0",
      catalogId: "agentflow.a2ui.v1",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["t0", "cp0", "btn0"] },
        { id: "t0", component: "Text", text: "배포 전략 선택" },
        {
          id: "cp0",
          component: "ChoicePicker",
          options: [
            { id: "canary", label: "카나리" },
            { id: "bluegreen", label: "블루그린" },
          ],
          value: { "@path": "/selected" },
        },
        { id: "btn0", component: "Button", child: "btn0_lbl", action: { event: { name: "next" } } },
        { id: "btn0_lbl", component: "Text", text: "계속" },
      ],
      dataModel: { selected: "" },
    });
    const blocks = [{ blockId: "it-1:0", fenceIndex: 0, a2ui: surfaceOf(), block: surfaceOf() }];
    useComposerStore.setState({ pendingFocus: null });
    const { sendMessage, surface } = mount(blocks);
    fireEvent.click(within(surface).getByRole("button", { name: "직접 쓸게요" }));
    expect(useComposerStore.getState().pendingFocus?.draftKey).toBe("s-1");
    expect(sendMessage).not.toHaveBeenCalled();
    cleanup();
    const past = mount(blocks, { current: false }).surface;
    expect(within(past).queryByRole("button", { name: "직접 쓸게요" })).toBeNull();
  });

  it("sends the shown answers when names are padded, labels are missing or defaults are not text", async () => {
    const { sendMessage, surface } = mount([
      {
        blockId: "it-1:0",
        fenceIndex: 0,
        block: {
          kind: "form",
          title: "준비한 것",
          fields: [
            { id: " place ", label: "장소 예약", type: "checkbox", defaultValue: true },
            { name: " ", id: "notice", label: "안내문", type: "checkbox", defaultValue: true },
            { id: "agree", type: "checkbox" },
            { id: "count", label: "인원", type: "number", defaultValue: 3 },
          ],
        },
      },
    ]);
    fireEvent.click(within(surface).getByRole("button", { name: /보내기|제출/ }));
    await waitFor(() =>
      expect(sendMessage).toHaveBeenCalledWith(
        "s-1",
        { text: "준비한 것\n장소 예약: 예\n안내문: 예\nagree: 아니요\n인원: 3" },
        "send",
      ),
    );
  });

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
      ),
    );
  });

  it("takes the [미확인] heading from the surface expression, not from the stored block", () => {
    const base = first();
    const a2ui = clone(base.a2ui) as { dataModel: Rec };
    a2ui.dataModel.unverified = [];
    const { surface } = mount(wire({ a2ui }));
    expect(surface.textContent).not.toContain("[미확인]");
    expect(surface.querySelector('[data-slot="decision-unverified"]')).toBeNull();
  });

  it("shows the heading and the stored unverified items when the surface data has them", () => {
    const { surface } = mount(wire());
    const items = surface.querySelectorAll('[data-slot="decision-unverified"] li');
    expect(Array.from(items, (li) => li.textContent)).toEqual([
      expect.stringContaining("없는 파일 근거"),
      expect.stringContaining("줄 초과 근거"),
    ]);
  });

  it("keeps the confirm button disabled until the surface binding is non-empty", () => {
    const base = first();
    const a2ui = clone(base.a2ui) as { components: Rec[] };
    const confirm = a2ui.components.find((node) => node.id === "confirm") as Rec;
    confirm.enabled = false;
    const { surface } = mount(wire({ a2ui }));
    fireEvent.click(within(surface).getByRole("button", { name: /안 A/ }));
    expect(confirmOf(surface).disabled).toBe(true);
  });

  it("reads the whole decision container when options sit at the block root", () => {
    const base = first();
    const content = base.block.content as Rec;
    const flat: Rec = { kind: "choice_list", title: base.block.title, ...content };
    const { surface } = mount(wire({ block: flat }));
    expect(surface.textContent).toContain("(파일 없음)");
    expect(surface.textContent).toContain("영향 범위: lib.rs 한 곳");
  });

  it("reads the decision container under payload", () => {
    const base = first();
    const payload = { kind: "choice_list", payload: base.block.content };
    const { surface } = mount(wire({ block: payload }));
    expect(surface.textContent).toContain("(줄 범위 밖)");
  });

  it("shows how many evidence checks were skipped", () => {
    const base = first();
    const block = clone(base.block) as { content: Rec };
    block.content.groundingSkipped = 3;
    const { surface } = mount(wire({ block: block as Rec }));
    expect(surface.textContent).toContain("검사 생략 3건");
  });

  it("does not mark an option with an empty id as active before any selection", () => {
    const block = {
      kind: "choice_list",
      title: "순서",
      content: {
        options: [
          { id: "", label: "이름 없음" },
          { id: "b", label: "B 안" },
        ],
      },
    };
    const { surface } = mount(wire({ block, a2ui: null }));
    const pressed = Array.from(surface.querySelectorAll("button[aria-pressed]"));
    expect(pressed.map((button) => button.getAttribute("aria-pressed"))).toEqual(["false"]);
    expect(surface.textContent).not.toContain("이름 없음");
  });

  it("does not offer a choice surface when every option lacks an id", () => {
    expect(
      hasChoiceOptions({ kind: "choice_list", content: { options: [{ id: "  " }, {}] } }),
    ).toBe(false);
    expect(
      hasChoiceOptions({ kind: "choice_list", content: { options: [{ id: "" }, { id: "b" }] } }),
    ).toBe(true);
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
    await waitFor(() => expect(sendMessage).toHaveBeenCalledWith("s-1", { text: shown }, "send"));
  });

  it("falls back to the cleaned id for the displayed and submitted name", async () => {
    const block = {
      kind: "choice_list",
      title: "순서",
      content: { options: [{ id: "\u202Etxt.exe" }] },
    };
    const { sendMessage, surface } = mount(wire({ block, a2ui: null }));
    const option = within(surface).getByRole("button", { name: "txt.exe" });
    expect(option.textContent).toBe("txt.exe");
    fireEvent.click(option);
    fireEvent.click(confirmOf(surface));
    await waitFor(() =>
      expect(sendMessage).toHaveBeenCalledWith("s-1", { text: "txt.exe" }, "send"),
    );
  });

  it("shows skipped evidence checks on a session form", () => {
    const block = {
      kind: "form",
      title: "정보",
      content: { fields: [{ id: "a", label: "A" }], groundingSkipped: 4 },
    };
    const { surface } = mount(wire({ block, a2ui: null }));
    expect(surface.textContent).toContain("검사 생략 4건");
  });

  it("lets an a2ui-less choice_list be picked and confirmed, using label then id as the name", async () => {
    const block = {
      kind: "choice_list",
      title: "순서",
      content: { options: [{ id: "x", label: "라벨 안" }, { id: "only-id" }] },
    };
    const { sendMessage, surface } = mount(wire({ block, a2ui: null }));
    expect(confirmOf(surface).disabled).toBe(true);
    fireEvent.click(within(surface).getByRole("button", { name: "only-id" }));
    fireEvent.click(confirmOf(surface));
    await waitFor(() =>
      expect(sendMessage).toHaveBeenCalledWith("s-1", { text: "only-id" }, "send"),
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
        new Promise<undefined>((resolveSend, rejectSend) => {
          release = () => (fail ? rejectSend(new Error("offline")) : resolveSend(undefined));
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
    release?.();
    await waitFor(() => expect(surface.textContent).toContain("전송됨"));
  });

  it("hides rendered fences by index, counting genui and a2ui fences together", () => {
    const text = [
      "먼저",
      "```GenUI",
      '{"kind":"table","title":"남겨야 할 표"}',
      "```",
      "그다음",
      "```a2ui",
      '{"kind":"choice_list","title":"가려질 선택"}',
      "```",
    ].join("\n");
    const blocks = wire().map((entry) => ({ ...entry, fenceIndex: 1 }));
    const { surface } = mount(blocks, { text });
    const container = surface.parentElement as HTMLElement;
    expect(container.textContent).toContain("남겨야 할 표");
    expect(container.textContent).not.toContain("가려질 선택");
  });

  it("keeps blank lines inside other code blocks when hiding a rendered fence", () => {
    const text = [
      "```python",
      "a = 1",
      "",
      "",
      "",
      "b = 2",
      "```",
      "",
      "",
      "",
      "```a2ui",
      '{"kind":"choice_list","title":"가려질 선택"}',
      "```",
    ].join("\n");
    expect(stripRenderedA2UiFences(text, renderableDecisionEntries(item(wire()).genuiBlocks))).toBe(
      ["```python", "a = 1", "", "", "", "b = 2", "```", "", "", ""].join("\n"),
    );
  });

  it("leaves a fence as raw code when its core entry cannot render", () => {
    const text = ["앞", "```a2ui", '{"kind":"mystery"}', "```"].join("\n");
    const blocks = [{ blockId: "it-1:0", fenceIndex: 0, block: { kind: "mystery", title: "x" } }];
    const rendered = renderableDecisionEntries(item(blocks).genuiBlocks);
    expect(rendered).toEqual([]);
    expect(stripRenderedA2UiFences(text, rendered)).toBe(text);
    const { surface } = mount(wire(), { text });
    expect(surface.parentElement?.textContent).not.toContain("mystery");
  });

  it("matches the choice_list kind after trimming and lowercasing", () => {
    const base = first();
    const block = { ...base.block, kind: " Choice_List " };
    const { surface } = mount(wire({ block, a2ui: null }));
    fireEvent.click(within(surface).getByRole("button", { name: /안 A/ }));
    expect(confirmOf(surface).disabled).toBe(false);
  });

  it("shows no [미확인] heading when only checks were skipped", () => {
    const base = first();
    const block = clone(base.block) as { content: Rec };
    block.content.groundingSkipped = 2;
    block.content.unverified = [];
    const a2ui = clone(base.a2ui) as { dataModel: Rec };
    a2ui.dataModel.unverified = [];
    const { surface } = mount(wire({ block: block as Rec, a2ui }));
    expect(surface.textContent).not.toContain("[미확인]");
    expect(surface.textContent).toContain("검사 생략 2건");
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

  it("separates display selection from explicit confirm for active Express ChoicePicker and locks or retries cleanly", async () => {
    const expressText = [
      "후보를 정리했습니다.",
      "<a2ui>",
      '$/selected = ""',
      "root = Card(Column([",
      '  Text("배포 전략 선택", "h2"),',
      '  ChoicePicker([{ id: "canary", label: "카나리 배포" }, { id: "bluegreen", label: "블루그린 배포" }], $/selected),',
      '  Button(Text("계속"), action=Event("choice.submit", { selected: $/selected }))',
      "]))",
      "</a2ui>",
      "선택 후 진행합니다.",
    ].join("\n");
    const expressSurface: Rec = {
      version: "1.0",
      surfaceId: "it-1:0",
      catalogId: "agentflow.a2ui.v1",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["t0", "cp0", "btn0"] },
        { id: "t0", component: "Text", text: "배포 전략 선택", variant: "h2" },
        {
          id: "cp0",
          component: "ChoicePicker",
          options: [
            { id: "canary", label: "카나리 배포" },
            { id: "bluegreen", label: "블루그린 배포" },
          ],
          value: { "@path": "/selected" },
        },
        {
          id: "btn0",
          component: "Button",
          child: "btn0_lbl",
          action: {
            event: { name: "choice.submit", context: { selected: { "@path": "/selected" } } },
          },
        },
        { id: "btn0_lbl", component: "Text", text: "계속" },
      ],
      dataModel: { selected: "" },
    };
    const blocks = [
      { blockId: "it-1:0", fenceIndex: 0, a2ui: expressSurface, block: expressSurface },
    ];

    let release: (() => void) | undefined;
    let fail = true;
    const { sendMessage, surface } = mount(blocks, {
      text: expressText,
      sendMessage: () =>
        new Promise<undefined>((resolveSend, rejectSend) => {
          release = () => (fail ? rejectSend(new Error("network")) : resolveSend(undefined));
        }),
    });
    const container = surface.parentElement as HTMLElement;
    expect(surface.querySelectorAll('[data-slot="genui-frame"]')).toHaveLength(1);
    expect(container.textContent).toContain("후보를 정리했습니다.");
    expect(container.textContent).toContain("선택 후 진행합니다.");
    expect(container.textContent).not.toContain("<a2ui>");
    expect(container.textContent).not.toContain("ChoicePicker(");

    const confirm = within(surface).getByRole("button", { name: "계속" }) as HTMLButtonElement;
    expect(confirm.disabled).toBe(true);

    const canaryBtn = within(surface).getByRole("button", { name: /카나리 배포/ });
    const blueGreenBtn = within(surface).getByRole("button", { name: /블루그린 배포/ });
    fireEvent.click(canaryBtn);
    fireEvent.click(blueGreenBtn);
    fireEvent.click(canaryBtn);
    expect(canaryBtn.getAttribute("aria-pressed")).toBe("true");
    expect(confirm.disabled).toBe(false);
    expect(sendMessage).not.toHaveBeenCalled();

    fireEvent.click(confirm);
    fireEvent.click(confirm);
    await waitFor(() =>
      expect(sendMessage).toHaveBeenCalledWith("s-1", { text: "카나리 배포" }, "send"),
    );
    expect(sendMessage).toHaveBeenCalledTimes(1);
    expect(confirm.disabled).toBe(true);

    release?.();
    await waitFor(() => expect(surface.textContent).toContain("전송하지 못했습니다"));
    expect(confirm.disabled).toBe(false);

    fail = false;
    fireEvent.click(confirm);
    fireEvent.click(confirm);
    await waitFor(() => expect(sendMessage).toHaveBeenCalledTimes(2));
    release?.();
    await waitFor(() => expect(surface.textContent).toContain("전송됨"));
    expect(confirm.disabled).toBe(true);
    fireEvent.click(confirm);
    expect(sendMessage).toHaveBeenCalledTimes(2);
  });

  it("separates typing from explicit submit for active Express Form and locks or retries cleanly", async () => {
    const expressFormText = [
      "<a2ui>",
      '$/env = ""',
      'root = Card(Column([Text("배포 정보"), TextField("환경", $/env), Button(Text("보내기"), action=Event("form.submit"))]))',
      "</a2ui>",
    ].join("\n");
    const expressFormSurface: Rec = {
      version: "1.0",
      surfaceId: "it-1:0",
      catalogId: "agentflow.a2ui.v1",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["t0", "tf0", "btn0"] },
        { id: "t0", component: "Text", text: "배포 정보" },
        { id: "tf0", component: "TextField", label: "환경", value: { "@path": "/env" } },
        {
          id: "btn0",
          component: "Button",
          child: "btn0_lbl",
          action: { event: { name: "form.submit" } },
        },
        { id: "btn0_lbl", component: "Text", text: "보내기" },
      ],
      dataModel: { env: "" },
    };
    const blocks = [
      { blockId: "it-1:0", fenceIndex: 0, a2ui: expressFormSurface, block: expressFormSurface },
    ];

    let release: (() => void) | undefined;
    let fail = true;
    const { sendMessage, surface } = mount(blocks, {
      text: expressFormText,
      sendMessage: () =>
        new Promise<undefined>((resolveSend, rejectSend) => {
          release = () => (fail ? rejectSend(new Error("timeout")) : resolveSend(undefined));
        }),
    });

    const input = within(surface).getByRole("textbox") as HTMLInputElement;
    const submit = within(surface).getByRole("button", { name: "보내기" }) as HTMLButtonElement;
    fireEvent.change(input, { target: { value: "staging" } });
    fireEvent.change(input, { target: { value: "staging-eu" } });
    expect(sendMessage).not.toHaveBeenCalled();

    fireEvent.click(submit);
    fireEvent.click(submit);
    await waitFor(() =>
      expect(sendMessage).toHaveBeenCalledWith(
        "s-1",
        { text: "배포 정보\n환경: staging-eu" },
        "send",
      ),
    );
    expect(sendMessage).toHaveBeenCalledTimes(1);
    expect(input.disabled).toBe(true);
    expect(submit.disabled).toBe(true);

    release?.();
    await waitFor(() => expect(surface.textContent).toContain("전송하지 못했습니다"));
    expect(input.disabled).toBe(false);
    expect(submit.disabled).toBe(false);

    fail = false;
    fireEvent.click(submit);
    await waitFor(() => expect(sendMessage).toHaveBeenCalledTimes(2));
    release?.();
    await waitFor(() => expect(surface.textContent).toContain("전송됨"));
    expect(input.disabled).toBe(true);
    expect(submit.disabled).toBe(true);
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
        { id: "btn0", component: "Button", child: "btn0_lbl", action: { event: { name: "next" } } },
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

  it("does not strip <a2ui> inside a Markdown code fence", () => {
    const fencedText = [
      "예시 코드입니다.",
      "```rust",
      'let dsl = "<a2ui>root = Card(Text(\\"코드 안\\"))</a2ui>";',
      "```",
    ].join("\n");
    const summarySurface: Rec = {
      version: "1.0",
      surfaceId: "it-1:0",
      catalogId: "agentflow.a2ui.v1",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "t0" },
        { id: "t0", component: "Text", text: "요약 카드" },
      ],
      dataModel: {},
    };
    const rendered = renderableDecisionEntries(
      item(
        [{ blockId: "it-1:0", fenceIndex: 0, a2ui: summarySurface, block: summarySurface }],
        fencedText,
      ).genuiBlocks,
    );
    expect(stripRenderedA2UiFences(fencedText, rendered)).toBe(fencedText);
  });

  it("renders 0 cards when rejected Express input has no genuiBlocks entry", () => {
    const rejectedText = [
      "앞",
      "<a2ui>",
      'root = Card(Modal(Text("blocked")))',
      "</a2ui>",
      "뒤",
    ].join("\n");
    const client = createMockClient();
    renderWithClient(
      <AssistantMessage item={item([], rejectedText)} streaming={false} sessionId="s-1" current />,
      client,
    );
    expect(screen.queryByTestId("session-inline-decision")).toBeNull();
    expect(stripRenderedA2UiFences(rejectedText, [])).toBe(rejectedText);
  });

  it("preserves both indices when a legacy a2ui fence and an Express sentinel coexist", () => {
    const mixedText = [
      "```a2ui",
      '{"kind":"choice_list","title":"레거시 선택","content":{"options":[{"id":"a","title":"안 A"}]}}',
      "```",
      "중간 설명",
      "<a2ui>",
      'root = Card(Text("익스프레스 요약 카드"))',
      "</a2ui>",
    ].join("\n");
    const expressSummary: Rec = {
      version: "1.0",
      surfaceId: "it-1:1",
      catalogId: "agentflow.a2ui.v1",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "t0" },
        { id: "t0", component: "Text", text: "익스프레스 요약 카드" },
      ],
      dataModel: {},
    };
    const blocks = [
      ...wire(),
      { blockId: "it-1:1", fenceIndex: 1, a2ui: expressSummary, block: expressSummary },
    ];

    const { surface } = mount(blocks, { text: mixedText });
    const container = surface.parentElement as HTMLElement;
    expect(surface.textContent).toContain("안 A");
    expect(surface.textContent).toContain("익스프레스 요약 카드");
    expect(container.textContent).toContain("중간 설명");
    expect(container.textContent).not.toContain("레거시 선택");
    expect(container.textContent).not.toContain("<a2ui>");
    expect(container.textContent).not.toContain("root = Card(");
  });

  it("renders multi-Text Express ChoicePicker heading, warning, and live dataModel note in order, separates option click from explicit confirm, and replays read-only", async () => {
    const tpl = (raw: string) => raw.replaceAll("#{", "$" + "{");
    const expressText = [
      "<a2ui>",
      '$/selected = ""',
      '$/target = "prod-kr"',
      "root = Card(Column([",
      '  Text("배포 전략 선택", "h2"),',
      '  Text("주의: 프로덕션 트래픽에 즉시 반영됩니다."),',
      tpl('  Text(formatString("현재 선택: #{/selected}")),'),
      '  ChoicePicker([{ id: "canary", label: "카나리 배포" }, { id: "bluegreen", label: "블루그린 배포" }], $/selected),',
      '  Button(Text("계속"), action=Event("choice.submit", { selected: $/selected }))',
      "]))",
      "</a2ui>",
    ].join("\n");
    const multiTextSurface: Rec = {
      version: "1.0",
      surfaceId: "it-multi:0",
      catalogId: "agentflow.a2ui.v1",
      root: "root",
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["t0", "t1", "t2", "cp0", "btn0"] },
        { id: "t0", component: "Text", text: "배포 전략 선택", variant: "h2" },
        { id: "t1", component: "Text", text: "주의: 프로덕션 트래픽에 즉시 반영됩니다." },
        {
          id: "t2",
          component: "Text",
          text: {
            "@call": "formatString",
            args: { value: tpl("대상: #{/target} / 선택: #{/selected}") },
          },
        },
        {
          id: "cp0",
          component: "ChoicePicker",
          options: [
            { id: "canary", label: "카나리 배포" },
            { id: "bluegreen", label: "블루그린 배포" },
          ],
          value: { "@path": "/selected" },
        },
        {
          id: "btn0",
          component: "Button",
          child: "btn0_lbl",
          action: {
            event: { name: "choice.submit", context: { selected: { "@path": "/selected" } } },
          },
        },
        { id: "btn0_lbl", component: "Text", text: "계속" },
      ],
      dataModel: { target: "prod-kr", selected: "" },
    };
    const blocks = [
      { blockId: "it-multi:0", fenceIndex: 0, a2ui: multiTextSurface, block: multiTextSurface },
    ];

    const active = mount(blocks, { text: expressText, current: true });
    const textBefore = active.surface.textContent ?? "";
    const titlePos = textBefore.indexOf("배포 전략 선택");
    const warningPos = textBefore.indexOf("주의: 프로덕션 트래픽에 즉시 반영됩니다.");
    const notePos = textBefore.indexOf("대상: prod-kr / 선택:");
    expect(titlePos).toBeGreaterThanOrEqual(0);
    expect(warningPos).toBeGreaterThan(titlePos);
    expect(notePos).toBeGreaterThan(warningPos);

    const canaryBtn = within(active.surface).getByRole("button", { name: /카나리 배포/ });
    fireEvent.click(canaryBtn);
    expect(active.sendMessage).not.toHaveBeenCalled();
    expect(active.surface.textContent).toContain("대상: prod-kr / 선택: canary");

    const confirmBtn = within(active.surface).getByRole("button", { name: "계속" });
    fireEvent.click(confirmBtn);
    await waitFor(() =>
      expect(active.sendMessage).toHaveBeenCalledWith("s-1", { text: "카나리 배포" }, "send"),
    );
    expect(active.sendMessage).toHaveBeenCalledTimes(1);
    cleanup();

    const replay = mount(blocks, { text: expressText, current: false });
    const replayFrame = replay.surface.querySelector('[data-slot="genui-frame"]') as HTMLElement;
    expect(replayFrame.getAttribute("data-readonly")).toBe("true");
    const replayText = replay.surface.textContent ?? "";
    const replayTitlePos = replayText.indexOf("배포 전략 선택");
    const replayWarningPos = replayText.indexOf("주의: 프로덕션 트래픽에 즉시 반영됩니다.");
    const replayNotePos = replayText.indexOf("대상: prod-kr / 선택:");
    expect(replayTitlePos).toBeGreaterThanOrEqual(0);
    expect(replayWarningPos).toBeGreaterThan(replayTitlePos);
    expect(replayNotePos).toBeGreaterThan(replayWarningPos);
    const replayCanary = within(replay.surface).getByRole("button", {
      name: /카나리 배포/,
    }) as HTMLButtonElement;
    expect(replayCanary.disabled).toBe(true);
    expect(replay.sendMessage).not.toHaveBeenCalled();
  });
});
