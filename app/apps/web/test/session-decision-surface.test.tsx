import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { AssistantMessageItem } from "@codeden/contracts";
import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AssistantMessage } from "@/components/thread/messages";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

afterEach(cleanup);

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
  expected: {
    genuiBlocks: Array<{
      fenceIndex: number;
      block: Record<string, unknown>;
      a2ui: Record<string, unknown>;
    }>;
  };
};

function assistantItem(genuiBlocks: unknown, text: string = fixture.assistantText) {
  return AssistantMessageItem.parse({
    id: "it-1",
    status: "completed",
    kind: "assistant_message",
    text,
    genuiBlocks,
  });
}

function wireBlocks(a2ui: Record<string, unknown> = fixture.expected.genuiBlocks[0]?.a2ui ?? {}) {
  const first = fixture.expected.genuiBlocks[0];
  return [
    {
      blockId: "it-1:0",
      fenceIndex: first?.fenceIndex ?? 0,
      block: first?.block,
      a2ui: { surfaceId: "it-1:0", ...a2ui },
    },
  ];
}

describe("session inline decision surface from core genuiBlocks", () => {
  it("keeps genuiBlocks through the item boundary schema", () => {
    expect(assistantItem(wireBlocks()).genuiBlocks).toHaveLength(1);
  });

  it("renders the A2UI surface with a gated confirm button and the grounding labels", async () => {
    const client = createMockClient();
    const sendMessage = vi.fn(async () => {});
    renderWithClient(
      <AssistantMessage item={assistantItem(wireBlocks())} streaming={false} sessionId="s-1" />,
      { ...client, sendMessage },
    );

    const surface = screen.getByTestId("session-inline-decision");
    expect(surface.textContent).toContain("[미확인]");
    expect(surface.textContent).toContain("(파일 없음)");
    expect(surface.textContent).toContain("(줄 범위 밖)");
    expect(surface.textContent).toContain("영향 범위: lib.rs 한 곳");
    expect(surface.textContent).toContain("추천: 안 A — 범위가 작다");

    const confirm = within(surface).getByRole("button", { name: "선택" }) as HTMLButtonElement;
    expect(confirm.disabled).toBe(true);

    fireEvent.click(within(surface).getByRole("button", { name: /안 A/ }));
    expect(confirm.disabled).toBe(false);

    fireEvent.click(confirm);
    await waitFor(() => expect(sendMessage).toHaveBeenCalledWith("s-1", { text: "안 A" }, "send"));
  });

  it("hides the raw a2ui fence only for rendered blocks", () => {
    const { container, rerender } = renderWithClient(
      <AssistantMessage item={assistantItem(wireBlocks())} streaming={false} sessionId="s-1" />,
    );
    expect(container.textContent).not.toContain("```a2ui");
    expect(container.textContent).not.toContain('"kind":"choice_list"');
    expect(container.textContent).toContain("두 안 중 하나를 골라 주세요.");
    rerender(
      <AssistantMessage item={assistantItem(undefined)} streaming={false} sessionId="s-1" />,
    );
    expect(container.textContent).toContain("choice_list");
  });

  it("counts genui and a2ui fences together, case-insensitively, when hiding rendered fences", () => {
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
    const blocks = wireBlocks().map((entry) => ({ ...entry, fenceIndex: 1 }));
    const { container } = renderWithClient(
      <AssistantMessage item={assistantItem(blocks, text)} streaming={false} sessionId="s-1" />,
    );
    expect(container.textContent).toContain("남겨야 할 표");
    expect(container.textContent).not.toContain("가려질 선택");
  });

  it("lists the stored unverified items from block.content with their host labels", () => {
    renderWithClient(
      <AssistantMessage item={assistantItem(wireBlocks())} streaming={false} sessionId="s-1" />,
    );
    const items = screen
      .getByTestId("session-inline-decision")
      .querySelectorAll('[data-slot="decision-unverified"] li');
    expect(Array.from(items, (li) => li.textContent)).toEqual([
      expect.stringContaining("없는 파일 근거"),
      expect.stringContaining("줄 초과 근거"),
    ]);
    expect(items[0]?.textContent).toContain("(파일 없음)");
    expect(items[1]?.textContent).toContain("(줄 범위 밖)");
  });

  it("shows no unverified heading when nothing is unverified", () => {
    const first = fixture.expected.genuiBlocks[0];
    const a2ui = JSON.parse(JSON.stringify(first?.a2ui)) as {
      dataModel: Record<string, unknown>;
    };
    a2ui.dataModel.unverified = [];
    a2ui.dataModel.unverifiedText = "";
    const block = JSON.parse(JSON.stringify(first?.block)) as {
      content: Record<string, unknown>;
    };
    block.content.unverified = [];
    renderWithClient(
      <AssistantMessage
        item={assistantItem([{ ...wireBlocks(a2ui)[0], block }])}
        streaming={false}
        sessionId="s-1"
      />,
    );
    expect(screen.getByTestId("session-inline-decision").textContent).not.toContain("[미확인]");
  });

  it("wraps long content instead of overflowing narrow widths", () => {
    renderWithClient(
      <AssistantMessage item={assistantItem(wireBlocks())} streaming={false} sessionId="s-1" />,
    );
    const surface = screen.getByTestId("session-inline-decision");
    expect(surface.className).toContain("min-w-0");
    expect(surface.className).toContain("max-w-full");
    const list = surface.querySelector('[data-slot="genui-choice-list"]');
    expect(list?.className).toContain("min-w-0");
    for (const text of list?.querySelectorAll("[data-option-id] p") ?? []) {
      expect(text.className).toContain("break-words");
    }
    const pill = surface.querySelector('[data-slot="decision-unverified"]');
    expect(pill?.className).toContain("flex-col");
  });
});
