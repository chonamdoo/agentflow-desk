import { describe, expect, it } from "vitest";
import {
  ParsedVision,
  parseProtectedAreas,
  parseVision,
  PutVisionRequest,
  PutVisionResponse,
  VisionResponse,
} from "../src";

describe("project vision HTTP contract", () => {
  const file = { projectId: "p1", path: ".agent-flow/VISION.md" };

  it("distinguishes an absent file from a missing or malformed document field", () => {
    const missing = { ...file, exists: false, vision: "" };
    expect(VisionResponse.parse(missing)).toEqual(missing);
    expect(VisionResponse.safeParse({ ...file, exists: true, contents: "old" }).success).toBe(false);
    expect(VisionResponse.safeParse({ ...missing, vision: null }).success).toBe(false);
  });

  it("requires a successful write and preserves the exact Markdown", () => {
    const vision = "## Goals\r\n- 안전한 배포  \r\n";
    const written = { ...file, exists: true, vision, ok: true };
    expect(PutVisionRequest.parse({ vision })).toEqual({ vision });
    expect(PutVisionRequest.safeParse({ contents: vision }).success).toBe(false);
    expect(PutVisionResponse.parse(written)).toEqual(written);
    expect(PutVisionResponse.safeParse({ ...written, ok: false }).success).toBe(false);
    expect(PutVisionResponse.safeParse({ ...written, exists: false }).success).toBe(false);
  });
});

describe("vision parsing (§10.1)", () => {
  it("reads sections and splits protected areas into globs and topics", () => {
    const parsed = parseVision(
      [
        "# Vision",
        "## Goals",
        "- Fast checkout",
        "## Target users",
        "- Small shops",
        "## Protected areas",
        "- `**/auth/**`",
        "- payments",
        "- LICENSE",
        "## Something else",
        "- ignored",
      ].join("\n"),
    );
    expect(ParsedVision.parse(parsed)).toEqual(parsed);
    expect(parsed.goals).toEqual(["Fast checkout"]);
    expect(parsed.users).toEqual(["Small shops"]);
    expect(parsed.protectedAreas.topics).toEqual(["payments"]);
    expect(parsed.protectedAreas.globs).toContain("**/auth/**");
    expect(parsed.protectedAreas.globs).toContain("**/billing/**");
    expect(parsed.protectedAreas.globs).toContain("LICENSE");
  });

  it("treats path-like bullets as globs", () => {
    expect(parseProtectedAreas(["src/secrets/* — keys", "Data migrations"])).toEqual({
      globs: ["src/secrets/*", "**/migrations/**", "**/*migration*.*"],
      topics: ["data migrations"],
    });
  });
});
