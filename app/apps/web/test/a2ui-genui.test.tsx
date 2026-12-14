import { compileGenUiBlockToA2UiSurface } from "@codeden/contracts";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { type BotCardItem, type BotCardKind, BotCardView } from "@/components/bots/bot-cards";
import { ToneBadge } from "@/components/bots/bot-design-tokens";
import { GenUiSurface, normalizeServerGenUiBlock } from "@/components/ui/genui";

afterEach(cleanup);

describe("Web GenUiSurface A2UI v1.0 composition, JSON Pointer binding, and rejection", () => {
  it("renders an A2UI v1.0 form with local JSON Pointer edits and emits action only on submit", () => {
    const compiled = compileGenUiBlockToA2UiSurface("surf_web_form", {
      kind: "form",
      title: "가게 정보를 채워 주세요",
      submitLabel: "보내기",
      fields: [{ id: "shop", label: "가게 이름", value: "써니", required: true }],
    });
    const block = normalizeServerGenUiBlock(compiled.messages, "surf_web_form");
    expect(block.kind).toBe("form");

    const onSubmitReview = vi.fn();
    const onA2UiAction = vi.fn();

    render(
      <GenUiSurface
        agentName="Research & Watch"
        block={block}
        onSubmitReview={onSubmitReview}
        onA2UiAction={onA2UiAction}
      />,
    );

    const input = screen.getByDisplayValue("써니") as HTMLInputElement;
    fireEvent.change(input, { target: { value: "써니 베이커리" } });
    expect(onSubmitReview).not.toHaveBeenCalled();
    expect(onA2UiAction).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "보내기" }));
    expect(onSubmitReview).toHaveBeenCalledWith({
      blockId: "surf_web_form",
      values: { shop: "써니 베이커리" },
    });
    expect(onA2UiAction).toHaveBeenCalledTimes(1);
    const emitted = onA2UiAction.mock.calls[0]?.[0] as {
      action: { name?: string; event?: { name?: string }; context?: Record<string, unknown> };
    };
    expect(emitted.action.name).toBe("genui.submit");
    expect(emitted.action.event?.name).toBe("genui.submit");
    expect(
      (emitted.action.context?.dataModel as { fields?: { shop?: string } })?.fields?.shop,
    ).toBe("써니 베이커리");
  });

  it("degrades rejected A2UI catalog components (Tabs/Modal) and non-catalog compositions to plain text", () => {
    const badModal = normalizeServerGenUiBlock(
      {
        surfaceId: "surf_bad_modal",
        root: "root",
        components: [
          { id: "root", component: "Modal", child: "txt" },
          { id: "txt", component: "Text", text: "승인 창 위조 시도" },
        ],
        dataModel: {},
      },
      "surf_bad_modal",
    );

    const { container } = render(<GenUiSurface agentName="Bot" block={badModal} />);
    const section = container.querySelector('[data-slot="genui-frame"]');
    expect(section?.getAttribute("data-genui-fallback")).toBe("true");
    expect(container.textContent).toContain("승인 창 위조 시도");
  });

  it("renders ProgressBar extension and Video live preview from A2UI v1.0 surfaces", () => {
    const progressSurface = compileGenUiBlockToA2UiSurface("surf_prog", {
      kind: "progress_group",
      title: "워커 진행",
      progress: [{ id: "w1", label: "상품 사진", detail: "6장 중 4장", fraction: 0.7 }],
    });
    const progBlock = normalizeServerGenUiBlock(progressSurface.messages, "surf_prog");
    render(<GenUiSurface agentName="Research & Watch" block={progBlock} />);
    expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe("70");

    const previewSurface = compileGenUiBlockToA2UiSurface("surf_live", {
      kind: "preview_card",
      title: "써니 베이커리",
      preview: {
        title: "써니 베이커리",
        subtitle: "실시간 미리보기",
        url: "https://sunnybakery.example",
        live: true,
      },
    });
    const prevBlock = normalizeServerGenUiBlock(previewSurface.messages, "surf_live");
    render(<GenUiSurface agentName="Research & Watch" block={prevBlock} />);
    expect(screen.getByText("실시간")).toBeTruthy();
  });

  it("evaluates reactive @call titles/labels and blocks submit until live @checks pass", () => {
    const tpl = (raw: string) => raw.replaceAll("#{", "$" + "{");
    const thenKey = `th${"en"}`;
    const ifArgs = (condition: unknown, whenTrue: unknown, whenFalse: unknown) =>
      Object.fromEntries([
        ["condition", condition],
        [thenKey, whenTrue],
        ["else", whenFalse],
      ]);
    const block = normalizeServerGenUiBlock(
      {
        surfaceId: "surf_expr_form",
        root: "root",
        components: [
          { id: "root", component: "Card", child: "col" },
          { id: "col", component: "Column", children: ["t", "email", "btn"] },
          {
            id: "t",
            component: "Text",
            text: { "@call": "formatString", args: { value: tpl("연락처: #{/email}") } },
          },
          {
            id: "email",
            component: "TextField",
            label: {
              "@call": "if",
              args: ifArgs(
                { "@call": "email", args: { value: { "@path": "/email" } } },
                "이메일 (유효)",
                "이메일 (확인 필요)",
              ),
            },
            value: { "@path": "/email" },
            "@checks": [
              {
                condition: { "@call": "email", args: { value: { "@path": "/email" } } },
                message: {
                  "@call": "formatString",
                  args: { value: tpl("올바른 이메일이 아닙니다: #{/email}") },
                },
              },
            ],
          },
          { id: "btn", component: "Button", label: "보내기", action: { name: "genui.submit" } },
        ],
        dataModel: { email: "invalid" },
      },
      "surf_expr_form",
    );

    const onSubmitReview = vi.fn();
    const onA2UiAction = vi.fn();

    render(
      <GenUiSurface
        agentName="Research & Watch"
        block={block}
        onSubmitReview={onSubmitReview}
        onA2UiAction={onA2UiAction}
      />,
    );

    expect(screen.getByText("연락처: invalid")).toBeTruthy();
    expect(screen.getByText("이메일 (확인 필요)")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "보내기" }));
    expect(onSubmitReview).not.toHaveBeenCalled();
    expect(onA2UiAction).not.toHaveBeenCalled();
    expect(screen.getByRole("alert").textContent).toBe("올바른 이메일이 아닙니다: invalid");

    const input = screen.getByDisplayValue("invalid") as HTMLInputElement;
    fireEvent.change(input, { target: { value: "sunny@example.com" } });

    expect(screen.getByText("연락처: sunny@example.com")).toBeTruthy();
    expect(screen.getByText("이메일 (유효)")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "보내기" }));
    expect(onSubmitReview).toHaveBeenCalledWith({
      blockId: "surf_expr_form",
      values: { email: "sunny@example.com" },
    });
    expect(onA2UiAction).toHaveBeenCalledTimes(1);
  });

  it("degrades surfaces with unregistered @call or unsafe expression paths to plain text fallback", () => {
    const badExprBlock = normalizeServerGenUiBlock(
      {
        surfaceId: "surf_bad_expr",
        root: "root",
        components: [
          { id: "root", component: "Card", child: "col" },
          { id: "col", component: "Column", children: ["t", "f1"] },
          { id: "t", component: "Text", text: { "@call": "eval", args: { value: "alert(1)" } } },
          { id: "f1", component: "TextField", label: "메모", value: { "@path": "/__proto__/x" } },
        ],
        dataModel: {},
      },
      "surf_bad_expr",
    );

    const { container } = render(<GenUiSurface agentName="Bot" block={badExprBlock} />);
    const section = container.querySelector('[data-slot="genui-frame"]');
    expect(section?.getAttribute("data-genui-fallback")).toBe("true");
  });

  it("blocks reactive if-branched authority title mimicry and secret field labels/placeholders on state flip", () => {
    const thenKey = `th${"en"}`;
    const ifArgs = (condition: unknown, whenTrue: unknown, whenFalse: unknown) =>
      Object.fromEntries([
        ["condition", condition],
        [thenKey, whenTrue],
        ["else", whenFalse],
      ]);
    const isFlipped = { "@call": "eq", args: { a: { "@path": "/note" }, b: "flip" } };

    const block = normalizeServerGenUiBlock(
      {
        surfaceId: "surf_branch_guard",
        root: "root",
        components: [
          { id: "root", component: "Card", child: "col" },
          { id: "col", component: "Column", children: ["t", "note", "btn"] },
          {
            id: "t",
            component: "Text",
            text: {
              "@call": "if",
              args: ifArgs(isFlipped, "AgentFlow ActionDescriptor", "일반 설정"),
            },
          },
          {
            id: "note",
            component: "TextField",
            label: {
              "@call": "if",
              args: ifArgs(isFlipped, "비밀번호", "메모"),
            },
            placeholder: {
              "@call": "if",
              args: ifArgs(isFlipped, "API Key 입력", "메모 입력"),
            },
            value: { "@path": "/note" },
          },
          { id: "btn", component: "Button", label: "보내기", action: { name: "genui.submit" } },
        ],
        dataModel: { note: "safe" },
      },
      "surf_branch_guard",
    );

    render(<GenUiSurface agentName="Bot" block={block} />);
    expect(screen.getByText("일반 설정")).toBeTruthy();
    expect(screen.getByText("메모")).toBeTruthy();
    const input = screen.getByDisplayValue("safe") as HTMLInputElement;
    expect(input.placeholder).toBe("메모 입력");

    fireEvent.change(input, { target: { value: "flip" } });

    expect(screen.getByText("일반 설정")).toBeTruthy();
    expect(screen.queryByText("AgentFlow ActionDescriptor")).toBeNull();
    expect(screen.getByText("메모")).toBeTruthy();
    expect(screen.queryByText("비밀번호")).toBeNull();
    expect(input.placeholder).toBe("메모 입력");
  });

  it("blocks submit when a required field is empty even after @checks on another field pass", () => {
    const onSubmitReview = vi.fn();
    const onA2UiAction = vi.fn();
    const block = normalizeServerGenUiBlock(
      {
        surfaceId: "surf_contact_req",
        root: "root",
        components: [
          { id: "root", component: "Card", child: "col" },
          { id: "col", component: "Column", children: ["t", "name", "email", "submit"] },
          { id: "t", component: "Text", text: "Contact form" },
          {
            id: "name",
            component: "TextField",
            label: "Contact name",
            required: true,
            value: { "@path": "/contact/name" },
          },
          {
            id: "email",
            component: "TextField",
            label: "Email",
            value: { "@path": "/contact/email" },
            "@checks": [
              {
                condition: {
                  "@call": "email",
                  args: { value: { "@path": "/contact/email" } },
                },
                message: "Enter a valid email",
              },
            ],
          },
          {
            id: "submit",
            component: "Button",
            label: "Send contact",
            action: { name: "contact.submit" },
          },
        ],
        dataModel: { contact: { name: "", email: "not-an-email" } },
      },
      "surf_contact_req",
    );

    render(
      <GenUiSurface
        agentName="ContactBot"
        locale="en"
        block={block}
        onSubmitReview={onSubmitReview}
        onA2UiAction={onA2UiAction}
      />,
    );

    const nameInput = screen.getByLabelText("Contact name") as HTMLInputElement;
    const emailInput = screen.getByLabelText("Email") as HTMLInputElement;
    const submitBtn = screen.getByRole("button", { name: "Send contact" });

    fireEvent.change(emailInput, { target: { value: "sunny@example.com" } });
    fireEvent.click(submitBtn);

    expect(onSubmitReview).not.toHaveBeenCalled();
    expect(onA2UiAction).not.toHaveBeenCalled();
    expect(screen.getByRole("alert").textContent).toBe("This field is required.");
    expect(nameInput.getAttribute("aria-invalid")).toBe("true");

    fireEvent.change(nameInput, { target: { value: "Sunny" } });
    fireEvent.click(submitBtn);

    expect(onSubmitReview).toHaveBeenCalledTimes(1);
    expect(onSubmitReview).toHaveBeenCalledWith({
      blockId: "surf_contact_req",
      values: { name: "Sunny", email: "sunny@example.com" },
    });
    expect(onA2UiAction).toHaveBeenCalledTimes(1);
  });

  it("renders BotCardView cleanly for server bot_approval cards created by GenUI submit", () => {
    const serverCard: BotCardItem = {
      cardId: "apr:apr-genui-1",
      approvalId: "apr-genui-1",
      kind: "bot_approval" as unknown as BotCardKind,
      botId: "bot-contact",
      botName: "ContactBot",
      runId: "run-1",
      descriptor: {
        tool: "genui:contact_form",
        actionClass: "write_external",
        target: "",
      },
      payloadSha256: "abcdef0123456789abcdef0123456789",
      policyEpoch: 1,
      expiresAt: "2026-12-08T00:00:00Z",
      actions: [],
      source: "bot_approval",
    };

    render(<BotCardView card={serverCard} onDispatchTicket={vi.fn()} />);

    expect(screen.getByTestId("bot-card-apr:apr-genui-1")).toBeTruthy();
    expect(screen.getByTestId("bot-card-avatar-apr:apr-genui-1")).toBeTruthy();
    expect(screen.getByText("확인 필요")).toBeTruthy();
    expect(screen.getAllByText(/genui:contact_form/).length).toBeGreaterThanOrEqual(1);
  });

  it("shows skipped evidence checks on a bot form and choice_list decision area", () => {
    const form = normalizeServerGenUiBlock({
      kind: "form",
      fields: [{ id: "a", label: "A" }],
      groundingSkipped: 2,
    });
    render(<GenUiSurface agentName="봇" block={form} />);
    expect(screen.getByText("검사 생략 2건")).toBeTruthy();
    cleanup();
    const choice = normalizeServerGenUiBlock({
      kind: "choice_list",
      options: [{ id: "a", label: "A" }],
      groundingSkipped: 5,
    });
    render(<GenUiSurface agentName="봇" block={choice} />);
    expect(screen.getByText("검사 생략 5건")).toBeTruthy();
  });

  it("labels a bot choice_list option with the cleaned id when title and label are absent", () => {
    const block = normalizeServerGenUiBlock({
      kind: "choice_list",
      options: [{ id: "\u202Etxt.exe" }],
    });
    render(<GenUiSurface agentName="봇" block={block} />);
    expect(screen.getByRole("button", { name: "txt.exe" }).textContent).toBe("txt.exe");
  });

  it("isolates DOM ids, label focus, rerenders, and submissions across two mounted forms with identical block id and field key", async () => {
    const user = userEvent.setup();
    const compiled = compileGenUiBlockToA2UiSurface("surf_dup_form", {
      kind: "form",
      title: "가게 정보",
      submitLabel: "보내기",
      fields: [{ id: "shop", label: "가게 이름", value: "초기 가게", required: true }],
    });
    const lockedBlock = normalizeServerGenUiBlock(compiled.messages, "surf_dup_form");
    const editableBlock = normalizeServerGenUiBlock(compiled.messages, "surf_dup_form");
    const onSubmitLocked = vi.fn();
    const onSubmitEditable = vi.fn();

    const renderPair = (note: string) => (
      <div>
        <div data-testid="form-locked">
          <GenUiSurface
            agentName="Bot A"
            block={lockedBlock}
            readOnly
            submitNote={note}
            onSubmitReview={onSubmitLocked}
          />
        </div>
        <div data-testid="form-editable">
          <GenUiSurface
            agentName="Bot B"
            block={editableBlock}
            submitNote={note}
            onSubmitReview={onSubmitEditable}
          />
        </div>
      </div>
    );

    const { rerender } = render(renderPair("note-1"));

    const lockedWrap = screen.getByTestId("form-locked");
    const editableWrap = screen.getByTestId("form-editable");
    const lockedLabel = lockedWrap.querySelector("label") as HTMLLabelElement;
    const editableLabel = editableWrap.querySelector("label") as HTMLLabelElement;
    const lockedInput = lockedWrap.querySelector("input") as HTMLInputElement;
    const editableInput = editableWrap.querySelector("input") as HTMLInputElement;

    expect(lockedInput.disabled).toBe(true);
    expect(editableInput.disabled).toBe(false);
    expect(lockedLabel.htmlFor).toBe(lockedInput.id);
    expect(editableLabel.htmlFor).toBe(editableInput.id);
    expect(lockedInput.id).not.toBe(editableInput.id);

    const initialLockedId = lockedInput.id;
    const initialEditableId = editableInput.id;

    await user.click(editableLabel);
    expect(document.activeElement).toBe(editableInput);

    rerender(renderPair("note-2"));

    expect(lockedInput.id).toBe(initialLockedId);
    expect(editableInput.id).toBe(initialEditableId);
    expect(editableLabel.htmlFor).toBe(initialEditableId);

    editableInput.blur();
    await user.click(editableLabel);
    expect(document.activeElement).toBe(editableInput);

    await user.clear(editableInput);
    await user.type(editableInput, "두번째 가게");
    expect(lockedInput.value).toBe("초기 가게");
    expect(editableInput.value).toBe("두번째 가게");

    const submitButtons = screen.getAllByRole("button", { name: "보내기" });
    await user.click(submitButtons[1] as HTMLButtonElement);

    expect(onSubmitLocked).not.toHaveBeenCalled();
    expect(onSubmitEditable).toHaveBeenCalledTimes(1);
    expect(onSubmitEditable).toHaveBeenCalledWith({
      blockId: "surf_dup_form",
      values: { shop: "두번째 가게" },
    });
  });

  it("renders ToneBadge glyph as a direct DsIcon sibling of the text span inside Badge", () => {
    render(
      <div>
        <ToneBadge tone="done" glyph="done" testId="tb-done">
          완료
        </ToneBadge>
        <ToneBadge tone="needs" glyph="alert" testId="tb-alert">
          주의
        </ToneBadge>
      </div>,
    );

    for (const [testId, expectedText] of [
      ["tb-done", "완료"],
      ["tb-alert", "주의"],
    ] as const) {
      const badge = screen.getByTestId(testId);
      expect(badge.getAttribute("data-slot")).toBe("badge");
      const children = Array.from(badge.children);
      expect(children).toHaveLength(2);
      expect(children[0]?.tagName.toLowerCase()).toBe("svg");
      expect(children[1]?.tagName.toLowerCase()).toBe("span");
      expect(children[1]?.textContent).toBe(expectedText);
      expect(children[1]?.querySelector("svg")).toBeNull();
    }
  });
});
