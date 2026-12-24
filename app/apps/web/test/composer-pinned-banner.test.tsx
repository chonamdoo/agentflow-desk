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
  it("omits the banner frame when pinnedBanner is absent", () => {
    const { container } = renderWithClient(
      <ComposerBox draftKey={DRAFT_KEY} placeholder="Write a message" onKeyDown={() => {}}>
        <span />
      </ComposerBox>,
    );

    expect(screen.queryByTestId("composer-pinned-banner")).toBeNull();
    expect(container.querySelector("fieldset")).not.toBeNull();
  });

  it("renders pinnedBanner inside the pinned banner container when provided", () => {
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
    expect(frame.contains(screen.getByTestId("draft-policy"))).toBe(true);
    expect(container.querySelector("fieldset")).not.toBeNull();
  });
});
