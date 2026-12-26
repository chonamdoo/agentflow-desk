import { describe, expect, it } from "vitest";
import { canUpdate } from "@/components/shell/update-banner";

describe("update actions by install source", () => {
  it("recognizes installation sources that support update actions", () => {
    expect(canUpdate({ source: "desktop" } as never)).toBe(true);
    expect(canUpdate({ source: "packaged" } as never)).toBe(true);
    expect(canUpdate({ source: "source" } as never)).toBe(false);
  });
});
