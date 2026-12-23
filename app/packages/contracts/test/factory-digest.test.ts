import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { FactoryDigest } from "../src/factory-api";

const response = JSON.parse(
  readFileSync(
    new URL(
      "../../../../server-rs/crates/af-desk-server/tests/fixtures/factory_digest_response.json",
      import.meta.url,
    ),
    "utf8",
  ),
) as unknown;

describe("factory digest server response", () => {
  it("is read by the web and keeps unknown values unknown", () => {
    const digest = FactoryDigest.parse(response);
    expect([digest.shipped.length, digest.rejected.length, digest.waiting.length]).toEqual([
      1, 2, 2,
    ]);
    expect(digest.rejected[1]?.reason).toBeNull();
    expect(digest.spend).toBeNull();
    expect(digest.spotChecks).toBeNull();
    expect(digest.followUps).toBeNull();
  });
});
