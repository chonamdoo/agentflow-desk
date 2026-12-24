import { afterEach, describe, expect, it, vi } from "vitest";
import { ElementActionRequestSchema } from "@/lib/api/mobile-qa-api";

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("mobile-qa-api", () => {
  it("rejects empty selector and non-ASCII input text before network call", () => {
    expect(
      ElementActionRequestSchema.safeParse({
        action: "tap",
        selector: {},
      }).success,
    ).toBe(false);

    expect(
      ElementActionRequestSchema.safeParse({
        action: "input",
        selector: { resourceId: "com.example.app:id/input" },
        inputText: "한글입력",
      }).success,
    ).toBe(false);

    expect(
      ElementActionRequestSchema.safeParse({
        action: "wait",
        selector: { text: "Ready" },
        timeoutMs: 99_999,
      }).success,
    ).toBe(false);
  });
});
