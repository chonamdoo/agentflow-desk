import { describe, expect, it } from "vitest";
import {
  type FactoryItemCost,
  FactoryLimits,
  hasItemBudget,
  itemBudgetReached,
  itemBudgetUsed,
} from "../src";

const cost: FactoryItemCost = {
  usd: 12.4,
  tokens: 4_100_000,
  estimatedUsd: 3.1,
  unpricedTurns: 1,
  turns: 42,
  sessions: 5,
  apiEquivalent: true,
  cap: { usd: 15, tokens: null, spentUsd: 9.3, spentTokens: 3_000_000 },
};

describe("factory item cost and the per-item cap (#325)", () => {
  it("says when the cap is set and when an item reached it", () => {
    const none = FactoryLimits.parse({});
    const usd = FactoryLimits.parse({ itemBudget: { usd: 5 } });
    const tokens = FactoryLimits.parse({ itemBudget: { tokens: 1_000 } });
    expect(hasItemBudget(none)).toBe(false);
    expect(hasItemBudget(usd)).toBe(true);
    expect(hasItemBudget(tokens)).toBe(true);
    expect(itemBudgetReached({ usd: 1e6, tokens: 1e9 }, none)).toBeNull();
    expect(itemBudgetReached({ usd: 4.99, tokens: 0 }, usd)).toBeNull();
    expect(itemBudgetReached({ usd: 5.1, tokens: 0 }, usd)).toBe("$5.10 of $5.00");
    expect(itemBudgetReached({ usd: 0, tokens: 999 }, tokens)).toBeNull();
    expect(itemBudgetReached({ usd: 0, tokens: 1_200 }, tokens)).toBe("1,200 of 1,000 tokens");
  });

  it("measures the share of the cap used", () => {
    expect(itemBudgetUsed(null)).toBeNull();
    expect(itemBudgetUsed(cost.cap)).toBeCloseTo(0.62);
    expect(itemBudgetUsed({ usd: 10, tokens: 1_000, spentUsd: 1, spentTokens: 900 })).toBeCloseTo(
      0.9,
    );
  });
});
