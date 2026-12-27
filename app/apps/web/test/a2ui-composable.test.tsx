import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { isBlockedButtonLabel } from "@/components/a2ui/card-view";
import { GenUiSurface, normalizeServerGenUiBlock } from "@/components/ui/genui";

const golden = JSON.parse(
  readFileSync(
    resolve(__dirname, "../../../../design/fixtures/a2ui_v1_composable_golden.json"),
    "utf8",
  ),
) as {
  buttonLabelChecks: { label: string; blocked: boolean }[];
  wireUnknownCards: { id: string; messages: unknown[]; expected: { textContains: string } }[];
  wireRefusedCards: { id: string; messages: unknown[] }[];
};

const surface = {
  version: "1.0",
  surfaceId: "s1",
  catalogId: "agentflow.a2ui.v1",
  root: "root",
  dataModel: { note: "", pick: "" },
  components: [
    { id: "root", component: "Card", child: "col" },
    { id: "col", component: "Column", children: ["title", "pick", "size", "note", "go"] },
    { id: "title", component: "Text", text: "대상 고르기", variant: "h2" },
    {
      id: "pick",
      component: "ChoicePicker",
      label: "플랫폼",
      options: [
        { id: "ios", label: "아이폰" },
        { id: "android", label: "안드로이드" },
      ],
      value: { "@path": "/pick" },
    },
    {
      id: "size",
      component: "ChoicePicker",
      label: "크기",
      options: [{ id: "s", label: "작게" }],
    },
    { id: "note", component: "TextField", label: "메모", value: { "@path": "/note" } },
    {
      id: "go",
      component: "Button",
      label: "계속",
      action: { event: { name: "card.reply", context: { pick: { "@path": "/pick" } } } },
    },
  ],
};

describe("composable A2UI cards", () => {
  it("splits two pickers into pages, keeps values and replies once", () => {
    const onCardReply = vi.fn();
    render(
      <GenUiSurface
        agentName="봇"
        block={normalizeServerGenUiBlock({ a2ui: surface, blockId: "s1" })}
        onCardReply={onCardReply}
      />,
    );
    expect(screen.getByText("1/2")).toBeTruthy();
    fireEvent.click(screen.getByLabelText("안드로이드"));
    fireEvent.click(screen.getByRole("button", { name: "다음" }));
    fireEvent.click(screen.getByLabelText("작게"));
    fireEvent.change(screen.getByLabelText("메모"), { target: { value: "급함" } });
    fireEvent.click(screen.getByRole("button", { name: "이전" }));
    expect((screen.getByLabelText("안드로이드") as HTMLInputElement).checked).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "다음" }));
    fireEvent.click(screen.getByRole("button", { name: "계속" }));
    expect(onCardReply).toHaveBeenCalledTimes(1);
    expect(onCardReply).toHaveBeenCalledWith({
      blockId: "s1",
      values: { pick: "android" },
      text: "대상 고르기\n플랫폼: 안드로이드\n크기: 작게\n메모: 급함",
    });
  });

  it("blocks the same button labels as the shared golden set", () => {
    for (const check of golden.buttonLabelChecks) {
      expect([check.label, isBlockedButtonLabel(check.label)]).toEqual([
        check.label,
        check.blocked,
      ]);
    }
  });

  it("shows only one refusal line for every refused golden wire card", () => {
    for (const card of golden.wireRefusedCards) {
      const view = render(
        <GenUiSurface agentName="봇" block={normalizeServerGenUiBlock(card.messages)} />,
      );
      expect([card.id, view.container.querySelector('[data-slot="a2ui-refused"]')]).not.toEqual([
        card.id,
        null,
      ]);
      expect(view.container.querySelectorAll("button, input")).toHaveLength(0);
      view.unmount();
    }
  });

  it("keeps only the text of a card with unknown components", () => {
    for (const card of golden.wireUnknownCards) {
      const view = render(
        <GenUiSurface agentName="봇" block={normalizeServerGenUiBlock(card.messages)} />,
      );
      expect(view.container.textContent).toContain(card.expected.textContains);
      expect(view.container.querySelectorAll("button, input")).toHaveLength(0);
      view.unmount();
    }
  });

  it("shows the server fallback of a stored session card", () => {
    const view = render(
      <GenUiSurface
        agentName="봇"
        block={normalizeServerGenUiBlock({
          kind: "fallback",
          fallbackText: "보여 줄 수 없는 카드예요",
          allowComposerReply: false,
        })}
      />,
    );
    expect(view.container.querySelector('[data-slot="a2ui-refused"]')).not.toBeNull();
  });
});
