import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import {
  BotDecisionCards,
  type FindBotMessageResult,
} from "@/components/bots/bot-original-message";
import { DecisionEvidenceItemView } from "@/components/ui/decision-card";

const scrolled = vi.fn();
beforeEach(() => {
  scrolled.mockClear();
  vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(scrolled);
  Object.defineProperty(Element.prototype, "animate", { configurable: true, value: vi.fn() });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  Reflect.deleteProperty(Element.prototype, "animate");
});

const press = () =>
  act(async () => {
    fireEvent.click(screen.getByRole("button", { name: /quoted words/ }));
  });

const ui = (
  onFind: (messageId: string, signal: AbortSignal) => Promise<FindBotMessageResult>,
  text = "",
) => (
  <>
    <p data-testid="bot-chat-msg-m1">{text}</p>
    <BotDecisionCards onFind={onFind}>
      <DecisionEvidenceItemView
        item={{ kind: "conversation_ref", quote: "quoted words", messageId: "m1" }}
      />
      <DecisionEvidenceItemView item={{ kind: "conversation_ref", quote: "older card" }} />
    </BotDecisionCards>
  </>
);

it("moves once per press however often the page renders, and leaves a quote without an id alone", async () => {
  const view = render(ui(async () => "found"));
  expect(screen.getAllByRole("button")).toHaveLength(1);
  expect(screen.getByText(/older card/).closest("button")).toBeNull();
  await press();
  expect(scrolled).toHaveBeenCalledTimes(1);
  for (const text of ["a", "ab", "abc"]) view.rerender(ui(async () => "found", text));
  expect(scrolled).toHaveBeenCalledTimes(1);
  await press();
  expect(scrolled).toHaveBeenCalledTimes(2);
});

const broken = new Error("search broke");
it.each([
  ["rejects", () => Promise.reject(broken)],
  [
    "throws at once",
    () => {
      throw broken;
    },
  ],
] as const)(
  "gives the buttons back and reports a failure when the search %s",
  async (_, search) => {
    render(ui(search));
    await press();
    expect(screen.getByRole("status").textContent).toMatch(/이전 대화를 불러오지 못했습니다/);
    expect(screen.getByRole<HTMLButtonElement>("button").disabled).toBe(false);
    expect(scrolled).not.toHaveBeenCalled();
  },
);

it("cancels the search when the cards go away, not when they render again", async () => {
  const signals: AbortSignal[] = [];
  const search = (_: string, signal: AbortSignal) => {
    signals.push(signal);
    return new Promise<FindBotMessageResult>(() => {});
  };
  const view = render(ui(search));
  await press();
  view.rerender(ui(search, "again"));
  expect(signals.map((signal) => signal.aborted)).toEqual([false]);
  view.unmount();
  expect(signals.map((signal) => signal.aborted)).toEqual([true]);
});
