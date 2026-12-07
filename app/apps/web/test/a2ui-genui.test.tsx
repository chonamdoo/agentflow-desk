import { compileGenUiBlockToA2UiSurface } from "@codeden/contracts";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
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
});
