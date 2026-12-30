import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { DsContextMenu } from "@/components/ui/context-menu";

describe("DsContextMenu scroll dismissal", () => {
  it("stays open on programmatic scroll and inside wheel, closes on outside wheel", () => {
    const onClose = vi.fn();
    render(
      <div>
        <div data-testid="outside">outside</div>
        <DsContextMenu
          open
          x={40}
          y={40}
          entries={[{ kind: "item", id: "copy", label: "복사" }]}
          onClose={onClose}
        />
      </div>,
    );

    const menu = screen.getByTestId("ds-context-menu");
    const item = screen.getByRole("menuitem", { name: "복사" });
    const outside = screen.getByTestId("outside");

    fireEvent.scroll(outside);
    fireEvent.scroll(window);
    fireEvent.wheel(menu);
    fireEvent.wheel(item);
    expect(onClose).not.toHaveBeenCalled();

    fireEvent.wheel(outside);
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("uses menuitemradio with aria-checked and restores focus after Enter selection without navigation", async () => {
    const onSelect = vi.fn();
    const onClose = vi.fn();
    const { rerender } = render(
      <div>
        <button type="button" data-testid="trigger">
          열기
        </button>
        <DsContextMenu
          open={false}
          x={40}
          y={40}
          entries={[]}
          onClose={onClose}
        />
      </div>,
    );
    const trigger = screen.getByTestId("trigger");
    trigger.focus();

    rerender(
      <div>
        <button type="button" data-testid="trigger">
          열기
        </button>
        <DsContextMenu
          open
          x={40}
          y={40}
          entries={[
            { kind: "item", id: "tier-0", label: "매번 확인", checked: true, onSelect },
            { kind: "item", id: "tier-1", label: "위험할 때만 확인", checked: false },
          ]}
          onClose={onClose}
        />
      </div>,
    );

    const checkedRadio = screen.getByRole("menuitemradio", { name: "매번 확인" });
    const uncheckedRadio = screen.getByRole("menuitemradio", { name: "위험할 때만 확인" });
    expect(checkedRadio.getAttribute("aria-checked")).toBe("true");
    expect(uncheckedRadio.getAttribute("aria-checked")).toBe("false");
    expect(checkedRadio.textContent).not.toContain("선택됨");

    fireEvent.keyDown(window, { key: "ArrowDown" });
    fireEvent.keyDown(window, { key: "Enter" });
    expect(onSelect).toHaveBeenCalledTimes(1);
    expect(onClose).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(document.activeElement).toBe(trigger));
  });
});
