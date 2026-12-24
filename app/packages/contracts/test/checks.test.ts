import { describe, expect, it } from "vitest";
import { StartSessionRequest, UpdateSessionRequest } from "../src";

const roundTrip = <T>(schema: { parse: (v: unknown) => T }, value: unknown): T =>
  schema.parse(JSON.parse(JSON.stringify(schema.parse(value))));

describe("project checks contracts", () => {
  it("turns the loop on when a session starts and with PATCH", () => {
    const start = roundTrip(StartSessionRequest, {
      projectId: "p1",
      untilChecksPass: true,
      checkRounds: 5,
    });
    expect(start).toMatchObject({ untilChecksPass: true, checkRounds: 5 });
    expect(StartSessionRequest.safeParse({ projectId: "p1", checkRounds: 0 }).success).toBe(false);
    expect(roundTrip(UpdateSessionRequest, { untilChecksPass: false })).toEqual({
      untilChecksPass: false,
    });
    expect(roundTrip(UpdateSessionRequest, { checkRounds: 2 })).toEqual({ checkRounds: 2 });
    // The commands never come from a request.
    expect(roundTrip(UpdateSessionRequest, { checkRounds: 2, checks: ["rm -rf /"] })).toEqual({
      checkRounds: 2,
    });
  });
});
