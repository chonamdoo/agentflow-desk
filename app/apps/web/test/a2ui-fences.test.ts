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

  it("removes only one trailing CR per LF-terminated line", () => {
    expect(extractA2UiFences("a\r\r\n```a2ui\r\n1\r\n```\r").textWithoutTargetFences).toBe("a\r");
  });
});
