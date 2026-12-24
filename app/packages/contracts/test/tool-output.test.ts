import { describe, expect, it } from "vitest";
import { appendToolOutput } from "../src/tool-output";

describe("appendToolOutput", () => {
  it("keeps short output whole, and cuts an oversized chunk or a split surrogate pair cleanly", () => {
    expect(appendToolOutput(appendToolOutput(undefined, "a\n", 10), "b\n", 10)).toEqual({
      text: "a\nb\n",
      truncated: false,
      totalBytes: 4,
    });
    expect(appendToolOutput({ text: "abc", truncated: false }, "0123456789xy", 10)).toEqual({
      text: "23456789xy",
      truncated: true,
      totalBytes: 15,
    });
    expect(appendToolOutput(undefined, "😀abc", 4)).toEqual({
      text: "abc",
      truncated: true,
      totalBytes: 7,
    });
  });
});
