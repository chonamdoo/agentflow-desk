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
});
