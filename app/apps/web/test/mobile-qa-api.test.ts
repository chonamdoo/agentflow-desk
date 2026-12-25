import { afterEach, describe, expect, it, vi } from "vitest";
import { ElementActionRequestSchema, isValidAndroidPackage } from "@/lib/api/mobile-qa-api";

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("mobile-qa-api", () => {
  it("validates Android package identifiers", () => {
    expect(isValidAndroidPackage("com.example.app")).toBe(true);
    expect(isValidAndroidPackage("a.b")).toBe(true);
    expect(isValidAndroidPackage("invalid")).toBe(false);
    expect(isValidAndroidPackage("com.example..bad")).toBe(false);
    expect(isValidAndroidPackage("../escape")).toBe(false);
  });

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
