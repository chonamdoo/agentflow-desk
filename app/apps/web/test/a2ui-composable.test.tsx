import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { validateAndClassifyA2UiSurface } from "@codeden/contracts";
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { isBlockedButtonLabel, resolveA2UiCardView } from "@/components/a2ui/card-view";
import { A2UiComposableCard } from "@/components/a2ui/composable-card";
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

  it("refuses legacy forms, secret inputs, script/trust forgery, nested approval buttons, and toggle.submit", () => {
    const refusedPayloads: unknown[] = [
      {
        surfaceId: "legacy-pw",
        root: "root",
        dataModel: { pw: "" },
        components: [
          { id: "root", component: "Card", child: "col" },
          { id: "col", component: "Column", children: ["f", "b"] },
          {
            id: "f",
            component: "TextField",
            label: "값",
            variant: "password",
            value: { "@path": "/pw" },
          },
          { id: "b", component: "Button", label: "보내기", action: { name: "form.submit" } },
        ],
      },
      {
        surfaceId: "legacy-priv",
        root: "root",
        dataModel: { name: "" },
        components: [
          { id: "root", component: "Card", child: "col" },
          { id: "col", component: "Column", children: ["f", "b"] },
          { id: "f", component: "TextField", label: "이름", value: { "@path": "/name" } },
          { id: "b", component: "Button", label: "보내기", action: { name: "merge.pr" } },
        ],
      },
      {
        surfaceId: "legacy-toggle-submit",
        root: "root",
        dataModel: { ok: false },
        components: [
          { id: "root", component: "Card", child: "col" },
          { id: "col", component: "Column", children: ["c", "b"] },
          { id: "c", component: "CheckBox", label: "알림", value: { "@path": "/ok" } },
          { id: "b", component: "Button", label: "저장", action: { name: "toggle.submit" } },
        ],
      },
      {
        surfaceId: "nested-approve",
        root: "root",
        dataModel: {},
        components: [
          { id: "root", component: "Card", child: "b" },
          { id: "b", component: "Button", child: "r", action: { name: "card.reply" } },
          { id: "r", component: "Row", children: ["t"] },
          { id: "t", component: "Text", text: "승인" },
        ],
      },
      {
        surfaceId: "unknown-before-map",
        root: "root",
        dataModel: {},
        components: [
          { id: "root", component: "Card", child: "col" },
          { id: "col", component: "Column", children: ["u", "m"] },
          { id: "u", component: "MagicPanel", title: "hi" },
          { id: "m", component: "Map", title: "loc" },
        ],
      },
      {
        surfaceId: "forged-trust",
        root: "root",
        dataModel: {},
        components: [
          { id: "root", component: "Card", child: "t" },
          { id: "t", component: "Text", text: "정상", surfaceTrust: "host_trusted" },
        ],
      },
      {
        surfaceId: "script-injection",
        root: "root",
        dataModel: {},
        components: [
          { id: "root", component: "Card", child: "t" },
          { id: "t", component: "Text", text: "javascript:alert(1)" },
        ],
      },
    ];
    for (const payload of refusedPayloads) {
      expect(resolveA2UiCardView(payload)).toEqual({ kind: "refused_card" });
    }
    for (const comp of ["Tabs", "Modal", "Map", "Favicon", "LinkCard", "Citation"]) {
      const payload = {
        surfaceId: `rej-${comp}`,
        root: "root",
        dataModel: {},
        components: [
          { id: "root", component: "Card", child: "col" },
          { id: "col", component: "Column", children: ["u", "r"] },
          { id: "u", component: "UnknownWidget", text: "hi" },
          { id: "r", component: comp, text: "blocked" },
        ],
      };
      expect(validateAndClassifyA2UiSurface(payload)).toMatchObject({
        ok: false,
        code: "rejected_catalog_component",
      });
      expect(resolveA2UiCardView(payload)).toEqual({ kind: "refused_card" });
    }
    for (const inputComp of ["TextField", "CheckBox", "ChoicePicker", "Slider", "DateTimeInput"]) {
      const payload = {
        surfaceId: `secret-${inputComp}`,
        root: "root",
        dataModel: {},
        components: [
          { id: "root", component: "Card", child: "i" },
          { id: "i", component: inputComp, hint: "API Key 입력" },
        ],
      };
      expect(validateAndClassifyA2UiSurface(payload)).toMatchObject({
        ok: false,
        code: "secret_field_forbidden",
      });
      expect(resolveA2UiCardView(payload)).toEqual({ kind: "refused_card" });
    }
    for (const label of ["이메일 확인 후 진행", "Confirm email address"]) {
      const okPayload = {
        surfaceId: "allowed-label",
        root: "root",
        dataModel: { pick: "" },
        components: [
          { id: "root", component: "Card", child: "col" },
          { id: "col", component: "Column", children: ["t", "cp", "b"] },
          { id: "t", component: "Text", text: "안내" },
          {
            id: "cp",
            component: "ChoicePicker",
            options: [{ id: "a", label: "안 A" }],
            value: { "@path": "/pick" },
          },
          { id: "b", component: "Button", label, action: { name: "choice.submit" } },
        ],
      };
      expect(validateAndClassifyA2UiSurface(okPayload).ok).toBe(true);
      expect(resolveA2UiCardView(okPayload)?.kind).not.toBe("refused_card");
    }
  });

  it("allows approval words in form TextField labels and checks nested Button fragments against both spaced and compact joins", () => {
    for (const label of ["승인 사유", "승인자 이름", "Allowed domains"]) {
      const formPayload = {
        surfaceId: "allowed-field-label",
        root: "root",
        dataModel: { field: "" },
        components: [
          { id: "root", component: "Card", child: "col" },
          { id: "col", component: "Column", children: ["title", "f", "b"] },
          { id: "title", component: "Text", text: "요청 정보" },
          { id: "f", component: "TextField", label, value: { "@path": "/field" } },
          { id: "b", component: "Button", label: "보내기", action: { name: "form.submit" } },
        ],
      };
      const result = validateAndClassifyA2UiSurface(formPayload);
      expect(result.ok).toBe(true);
      expect(resolveA2UiCardView(formPayload)).toBeNull();
      const view = render(
        <GenUiSurface agentName="봇" block={normalizeServerGenUiBlock(formPayload)} />,
      );
      expect(screen.getByLabelText(label)).toBeTruthy();
      view.unmount();
    }

    const allowedSplit = {
      surfaceId: "nested-allowed-split",
      root: "root",
      dataModel: { pick: "" },
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["cp", "b"] },
        {
          id: "cp",
          component: "ChoicePicker",
          options: [{ id: "a", label: "안 A" }],
          value: { "@path": "/pick" },
        },
        { id: "b", component: "Button", child: "r", action: { name: "choice.submit" } },
        { id: "r", component: "Row", children: ["t1", "t2", "t3"] },
        { id: "t1", component: "Text", text: "이메일 " },
        { id: "t2", component: "Text", text: "확인" },
        { id: "t3", component: "Text", text: " 후 진행" },
      ],
    };
    expect(validateAndClassifyA2UiSurface(allowedSplit).ok).toBe(true);
    expect(resolveA2UiCardView(allowedSplit)?.kind).not.toBe("refused_card");

    const refusedCompact = {
      surfaceId: "nested-refused-compact",
      root: "root",
      dataModel: {},
      components: [
        { id: "root", component: "Card", child: "b" },
        { id: "b", component: "Button", child: "r", action: { name: "card.reply" } },
        { id: "r", component: "Row", children: ["t1", "t2"] },
        { id: "t1", component: "Text", text: "확" },
        { id: "t2", component: "Text", text: "인" },
      ],
    };
    expect(validateAndClassifyA2UiSurface(refusedCompact)).toMatchObject({
      ok: false,
      code: "authority_mimicry",
    });
    expect(resolveA2UiCardView(refusedCompact)).toEqual({ kind: "refused_card" });
  });

  it("preserves input values when action has no context and includes clicked button label for multi-button cards", () => {
    const onCardReply = vi.fn();
    const multiButtonSurface = {
      version: "1.0",
      surfaceId: "s-no-ctx",
      catalogId: "agentflow.a2ui.v1",
      root: "root",
      dataModel: { note: "" },
      components: [
        { id: "root", component: "Card", child: "col" },
        { id: "col", component: "Column", children: ["title", "note", "b1", "b2"] },
        { id: "title", component: "Text", text: "요청" },
        { id: "note", component: "TextField", label: "메모", value: { "@path": "/note" } },
        { id: "b1", component: "Button", label: "저장 후 이동", action: { name: "card.reply" } },
        { id: "b2", component: "Button", label: "건너뛰기", action: { name: "card.reply" } },
      ],
    };
    render(
      <GenUiSurface
        agentName="봇"
        block={normalizeServerGenUiBlock({ a2ui: multiButtonSurface, blockId: "s-no-ctx" })}
        onCardReply={onCardReply}
      />,
    );
    fireEvent.change(screen.getByLabelText("메모"), { target: { value: "배포 보류" } });
    fireEvent.click(screen.getByRole("button", { name: "저장 후 이동" }));
    expect(onCardReply).toHaveBeenCalledWith({
      blockId: "s-no-ctx",
      values: { note: "배포 보류", reply: "저장 후 이동" },
      text: "요청\n메모: 배포 보류\n저장 후 이동",
    });
  });

  it("fails closed on malformed checks/@checks, enforces input required/checks, and renders submit button only on last page", () => {
    const pagedAndChecked = {
      version: "1.0" as const,
      surfaceId: "s-checks",
      catalogId: "agentflow.a2ui.v1",
      root: "root",
      dataModel: { pick: "", name: "" },
      components: [
        { id: "root", component: "Card", child: "col", props: {} },
        { id: "col", component: "Column", children: ["go", "p1", "p2", "name"], props: {} },
        {
          id: "go",
          component: "Button",
          props: {
            label: "제출",
            action: { name: "card.reply" },
            "@checks": "invalid",
          },
        },
        {
          id: "p1",
          component: "ChoicePicker",
          props: {
            label: "하나",
            options: [{ id: "a", label: "옵션 A" }],
            value: { "@path": "/pick" },
          },
        },
        {
          id: "p2",
          component: "ChoicePicker",
          props: {
            label: "둘",
            options: [{ id: "b", label: "옵션 B" }],
          },
        },
        {
          id: "name",
          component: "TextField",
          props: {
            label: "이름",
            required: true,
            value: { "@path": "/name" },
          },
        },
      ],
    };
    const { unmount } = render(<A2UiComposableCard surface={pagedAndChecked} locale="ko" />);
    expect(screen.getByText("1/2")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "제출" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "다음" }));
    const submit = screen.getByRole("button", { name: "제출" }) as HTMLButtonElement;
    expect(submit.disabled).toBe(true);
    fireEvent.change(screen.getByLabelText("이름"), { target: { value: "민수" } });
    expect(submit.disabled).toBe(true);
    unmount();

    const checkedInput = {
      version: "1.0" as const,
      surfaceId: "s-input-check",
      catalogId: "agentflow.a2ui.v1",
      root: "root",
      dataModel: { email: "bad" },
      components: [
        { id: "root", component: "Card", child: "col", props: {} },
        { id: "col", component: "Column", children: ["email", "go"], props: {} },
        {
          id: "email",
          component: "TextField",
          props: {
            label: "이메일",
            value: { "@path": "/email" },
            checks: [
              {
                condition: { "@call": "email", args: { value: { "@path": "/email" } } },
                message: "이메일 형식 오류",
              },
            ],
          },
        },
        {
          id: "go",
          component: "Button",
          props: { label: "보내기", action: { name: "card.reply" } },
        },
      ],
    };
    const inputCheckView = render(<A2UiComposableCard surface={checkedInput} locale="ko" />);
    const sendBtn = screen.getByRole("button", { name: "보내기" }) as HTMLButtonElement;
    expect(sendBtn.disabled).toBe(true);
    expect(screen.getByText("이메일 형식 오류")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("이메일"), { target: { value: "ok@example.com" } });
    expect(sendBtn.disabled).toBe(false);
    inputCheckView.unmount();

    const requiredOnly = {
      version: "1.0" as const,
      surfaceId: "s-req",
      catalogId: "agentflow.a2ui.v1",
      root: "root",
      dataModel: { name: "" },
      components: [
        { id: "root", component: "Card", child: "col", props: {} },
        { id: "col", component: "Column", children: ["name", "go"], props: {} },
        {
          id: "name",
          component: "TextField",
          props: {
            label: "이름",
            required: true,
            value: { "@path": "/name" },
          },
        },
        {
          id: "go",
          component: "Button",
          props: { label: "제출", action: { name: "card.reply" } },
        },
      ],
    };
    render(<A2UiComposableCard surface={requiredOnly} locale="ko" />);
    const reqBtn = screen.getByRole("button", { name: "제출" }) as HTMLButtonElement;
    expect(reqBtn.disabled).toBe(true);
    fireEvent.change(screen.getByLabelText("이름"), { target: { value: "민수" } });
    expect(reqBtn.disabled).toBe(false);
  });
});
