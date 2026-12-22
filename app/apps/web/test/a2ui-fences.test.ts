import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { scanA2UiSentinelBlocks, stripA2UiFencesByIndex } from "@/lib/a2ui-fences";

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
    const { fences, textWithoutTargetFences } = fenceCase.expected;
    const indexes = fences.map(({ index }) => index);
    expect(stripA2UiFencesByIndex(fenceCase.text, new Set(indexes))).toBe(textWithoutTargetFences);
    const untouched = stripA2UiFencesByIndex(fenceCase.text, new Set());
    for (const index of indexes) {
      expect(stripA2UiFencesByIndex(fenceCase.text, new Set([index]))).not.toBe(untouched);
    }
    expect(stripA2UiFencesByIndex(fenceCase.text, new Set([fences.length]))).toBe(untouched);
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
    const stripped = stripA2UiFencesByIndex(
      finalCr?.text ?? "",
      new Set(finalCr?.expected.fences.map(({ index }) => index)),
    );
    expect(stripped).toBe(finalCr?.expected.textWithoutTargetFences);
    expect(stripped.endsWith("\r")).toBe(true);
  });

  it("strips outside-fence Express and DirectJson sentinels using legacy_fence_count + offset", () => {
    const text = [
      "먼저",
      "```a2ui",
      '{"kind":"choice_list"}',
      "```",
      "<a2ui>",
      'root = Card(Text("요약"))',
      "</a2ui>",
      "<a2ui-json>",
      '[{"version":"1.0"}]',
      "</a2ui-json>",
      "끝",
    ].join("\n");

    const sentinels = scanA2UiSentinelBlocks(text, 1);
    expect(sentinels.map((s) => ({ index: s.index, kind: s.kind }))).toEqual([
      { index: 1, kind: "express" },
      { index: 2, kind: "direct_json" },
    ]);

    expect(stripA2UiFencesByIndex(text, new Set([1]))).toBe(
      [
        "먼저",
        "```a2ui",
        '{"kind":"choice_list"}',
        "```",
        "<a2ui-json>",
        '[{"version":"1.0"}]',
        "</a2ui-json>",
        "끝",
      ].join("\n"),
    );
    expect(stripA2UiFencesByIndex(text, new Set([0, 1, 2]))).toBe(["먼저", "끝"].join("\n"));
  });

  it("preserves indices when an Express sentinel precedes a legacy fence and ignores fenced sentinels", () => {
    const text = [
      "<a2ui>",
      'root = Card(Text("선행"))',
      "</a2ui>",
      "```rust",
      'let raw = "<a2ui>root = Card(Text(\\"no\\"))</a2ui>";',
      "```",
      "```a2ui",
      '{"kind":"choice_list"}',
      "```",
    ].join("\n");

    const sentinels = scanA2UiSentinelBlocks(text, 1);
    expect(sentinels).toHaveLength(1);
    expect(sentinels[0]?.index).toBe(1);

    expect(stripA2UiFencesByIndex(text, new Set([1]))).toBe(
      [
        "```rust",
        'let raw = "<a2ui>root = Card(Text(\\"no\\"))</a2ui>";',
        "```",
        "```a2ui",
        '{"kind":"choice_list"}',
        "```",
      ].join("\n"),
    );
    expect(stripA2UiFencesByIndex(text, new Set([0, 1]))).toBe(
      ["```rust", 'let raw = "<a2ui>root = Card(Text(\\"no\\"))</a2ui>";', "```"].join("\n"),
    );
  });

  it("strips inline sentinel blocks without dropping surrounding prose", () => {
    const text = '요약 <a2ui>root = Card(Text("인라인"))</a2ui> 끝';
    expect(stripA2UiFencesByIndex(text, new Set([0]))).toBe("요약  끝");
    expect(stripA2UiFencesByIndex(text, new Set([1]))).toBe(text);
  });
});
