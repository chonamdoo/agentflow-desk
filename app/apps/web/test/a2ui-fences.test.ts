import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { extractA2UiFences, stripA2UiFencesByIndex } from "@/lib/a2ui-fences";

interface FenceCase {
  id: string;
  text: string;
  expected: {
    fences: { index: number; json: string }[];
    textWithoutTargetFences: string;
  };
}

const fixture = JSON.parse(
  readFileSync(
    resolve(
      import.meta.dirname,
      "../../../../design/fixtures/decision-cards/core-a2ui/02-fence-extraction.json",
    ),
    "utf8",
  ),
) as { cases: FenceCase[] };

describe("a2ui fence extraction shared fixture", () => {
  it.each(fixture.cases.map((c) => [c.id, c] as const))("%s", (_id, fenceCase) => {
    const result = extractA2UiFences(fenceCase.text);
    expect(result.fences.map(({ index, json }) => ({ index, json }))).toEqual(
      fenceCase.expected.fences,
    );
    expect(result.textWithoutTargetFences).toBe(fenceCase.expected.textWithoutTargetFences);
  });

  it("removes only the fences whose index was rendered", () => {
    const text = "a\n```a2ui\n1\n```\nb\n~~~genui\n2\n~~~\nc";
    expect(stripA2UiFencesByIndex(text, new Set([1]))).toBe("a\n```a2ui\n1\n```\nb\nc");
  });

  it("covers the line-ending and whitespace cases of fixture 02", () => {
    const required = [
      "bare_cr_is_not_a_line_break",
      "crlf_line_endings",
      "nel_indented_fences",
      "fs_control_is_not_whitespace",
      "info_trailing_nel_is_whitespace",
      "close_trailing_nel_is_whitespace",
      "info_trailing_fs_is_not_whitespace",
      "close_trailing_fs_does_not_close",
      "final_line_cr_without_lf_is_kept",
    ];
    const ids = fixture.cases.map((c) => c.id);
    for (const id of required) expect(ids).toContain(id);
    const finalCr = fixture.cases.find((c) => c.id === "final_line_cr_without_lf_is_kept");
    expect(finalCr?.text.endsWith("\r")).toBe(true);
    const result = extractA2UiFences(finalCr?.text ?? "");
    expect(result.textWithoutTargetFences).toBe(finalCr?.expected.textWithoutTargetFences);
    expect(result.textWithoutTargetFences.endsWith("\r")).toBe(true);
  });
});
