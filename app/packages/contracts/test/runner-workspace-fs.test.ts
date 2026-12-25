import { describe, expect, it } from "vitest";
import { GitCredential } from "../src";

describe("workspace.prepare clone (remote runners §9.1)", () => {
  it("scopes a credential to one https origin", () => {
    const credential = (scope: string) => ({ scope, username: "x-access-token", password: "t" });
    expect(GitCredential.parse(credential("https://github.example:8443")).scope).toBe(
      "https://github.example:8443",
    );
    // Missing, not https, with a path, credentials or anything git would read as more config.
    for (const scope of [
      "",
      "http://github.com",
      "https://github.com/acme",
      "https://u:p@github.com",
      "https://github.com.helper=x",
      "https://github.com x",
    ]) {
      expect(() => GitCredential.parse(credential(scope)), scope).toThrow();
    }
    expect(() => GitCredential.parse({ username: "x-access-token", password: "t" })).toThrow();
  });
});
