import { describe, expect, it } from "vitest";
import {
  HideProviderHistoryRequest,
  HideProviderHistoryResponse,
  ProviderHistoryResponse,
} from "../src";

function roundTrip<T>(schema: { parse: (v: unknown) => T }, value: unknown): T {
  const first = schema.parse(value);
  const second = schema.parse(JSON.parse(JSON.stringify(first)));
  expect(second).toEqual(first);
  return second;
}

const entry = {
  resumeToken: "019a-thread",
  preview: "You are the independent reviewer of pull request #12.",
  updatedAt: "2026-11-14T10:00:00.000Z",
};

describe("provider history contracts", () => {
  it("round-trips the API, and hiding needs confirm: true", () => {
    roundTrip(ProviderHistoryResponse, {
      providerId: "codex",
      recorded: 3,
      entries: [{ ...entry, sessionId: "s1", sessionTitle: null }],
    });
    roundTrip(HideProviderHistoryResponse, {
      providerId: "codex",
      hidden: ["a"],
      missing: [],
      failed: [],
    });
    expect(HideProviderHistoryRequest.parse({ confirm: true })).toEqual({ confirm: true });
    for (const body of [{}, { confirm: false }, { confirm: "true" }]) {
      expect(HideProviderHistoryRequest.safeParse(body).success).toBe(false);
    }
  });
});
