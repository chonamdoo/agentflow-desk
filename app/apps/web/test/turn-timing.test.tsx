import { act } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useTurnTiming } from "@/components/work-assist/turn-timing";
import { createMockClient } from "@/lib/api/mock";
import type { TurnTiming } from "@/lib/api/turn-timing-api";
import { renderWithClient } from "./utils";

beforeEach(() => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
});

afterEach(() => {
  vi.useRealTimers();
});

const provisional: TurnTiming = {
  turnId: "turn-1",
  startedAtMs: 1,
  startedAtSource: "turn.started_at",
  budgetMs: 1000,
  inactivityBudgetMs: null,
  isRunDoneTruth: false,
};

function Probe() {
  useTurnTiming("session-1", "turn-1");
  return null;
}

it.each([
  { answer: null, reads: 1 },
  { answer: provisional, reads: 5 },
  { answer: { ...provisional, startedAtSource: "agent.turn.started" }, reads: 1 },
])("reads the timing $reads time(s) for $answer.startedAtSource", async ({ answer, reads }) => {
  const get = vi.fn(async () => answer);
  renderWithClient(<Probe />, { ...createMockClient(), turnTiming: { get } });
  await act(() => vi.advanceTimersByTimeAsync(60_000));
  expect(get).toHaveBeenCalledTimes(reads);
});

it("counts failed reads toward the same limit", async () => {
  const get = vi.fn(async (): Promise<TurnTiming> => {
    throw new Error("unreachable");
  });
  get.mockImplementationOnce(async () => provisional);
  renderWithClient(<Probe />, { ...createMockClient(), turnTiming: { get } });
  await act(() => vi.advanceTimersByTimeAsync(60_000));
  expect(get).toHaveBeenCalledTimes(5);
});
