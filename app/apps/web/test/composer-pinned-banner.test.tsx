import { screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ComposerBox } from "@/components/composer/composer-box";
import { useComposerStore } from "@/stores/composer";
import { renderWithClient } from "./utils";

const DRAFT_KEY = "pinned-banner-test";

afterEach(() => {
  useComposerStore.setState({ drafts: {} });
});

describe("ComposerBox pinnedBanner framing", () => {
  it("renders a full rounded fieldset and omits the banner frame when pinnedBanner is absent", () => {
    const { container } = renderWithClient(
      <ComposerBox draftKey={DRAFT_KEY} placeholder="Write a message" onKeyDown={() => {}}>
        <span />
      </ComposerBox>,
    );

    expect(screen.queryByTestId("composer-pinned-banner")).toBeNull();
    const fieldset = container.querySelector("fieldset");
    expect(fieldset).not.toBeNull();
    expect(fieldset?.className).toContain("message-box");
    expect(fieldset?.className).not.toContain("rounded-t-none");
    expect(fieldset?.className).not.toContain("border-t-0");
  });

  it("wraps pinnedBanner in an opaque top-framed container seamlessly joined to the fieldset", () => {
    const { container } = renderWithClient(
      <ComposerBox
        draftKey={DRAFT_KEY}
        placeholder="Write a message"
        onKeyDown={() => {}}
        pinnedBanner={
          <div role="status" data-testid="draft-policy">
            Policy alternatives
          </div>
        }
      >
        <span />
      </ComposerBox>,
    );

    const frame = screen.getByTestId("composer-pinned-banner");
    expect(frame.className).toContain("rounded-t-[var(--r-composer)]");
    expect(frame.className).toContain("border-[var(--line-2,var(--border))]");
    expect(frame.className).toContain("bg-[var(--s2,var(--muted))]");
    expect(frame.contains(screen.getByTestId("draft-policy"))).toBe(true);

    const fieldset = container.querySelector("fieldset");
    expect(fieldset).not.toBeNull();
    expect(fieldset?.className).toContain("message-box");
    expect(fieldset?.className).toContain("rounded-t-none");
    expect(fieldset?.className).toContain("border-t-0");
  });
});
