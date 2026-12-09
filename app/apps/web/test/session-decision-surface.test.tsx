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
import { renderWithClient } from "./utils";

afterEach(cleanup);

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
  const sendMessage = vi.fn(opts.sendMessage ?? (async () => {}));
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
});
