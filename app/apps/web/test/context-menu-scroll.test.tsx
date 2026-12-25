import { fireEvent, render, screen } from "@testing-library/react";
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
});
