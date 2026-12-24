import { compileGenUiBlockToA2UiSurface } from "@codeden/contracts";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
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
});
