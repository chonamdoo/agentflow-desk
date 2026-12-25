import { describe, expect, it } from "vitest";
import { githubPrId, parseGithubPrId } from "../src";

describe("github contracts", () => {
  it("builds and parses PR ids", () => {
    expect(githubPrId("p:1-2", 7)).toBe("p:1-2:7");
    expect(parseGithubPrId("p:1-2:7")).toEqual({ projectId: "p:1-2", number: 7 });
    expect(parseGithubPrId("nope")).toBeNull();
    expect(parseGithubPrId("p:0")).toBeNull();
  });
});
