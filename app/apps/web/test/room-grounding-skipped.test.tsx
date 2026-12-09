import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import {
  DecisionRoomCardEvidence,
  parseRoomOwnerCardDecision,
} from "@/components/ui/decision-card";

afterEach(cleanup);

const OPTIONS = JSON.stringify([{ optionId: "a", label: "안 A", actionKind: "dismiss" }]);

describe("room card groundingSkipped", () => {
  it("treats a card whose only evidence is groundingSkipped as present and shows the count", () => {
    const decision = parseRoomOwnerCardDecision({
      optionsJson: OPTIONS,
      evidenceJson: JSON.stringify({ groundingSkipped: 3 }),
    });
    expect(decision.evidenceState).toBe("present");
    expect(decision.evidence.groundingSkipped).toBe(3);
    render(<DecisionRoomCardEvidence cardId="c1" decision={decision} />);
    expect(screen.getByText("검사 생략 3건")).toBeTruthy();
  });

  it("ignores a non-positive or non-integer groundingSkipped", () => {
    for (const value of [0, -1, 1.5, "2"]) {
      const decision = parseRoomOwnerCardDecision({
        optionsJson: OPTIONS,
        evidenceJson: JSON.stringify({ groundingSkipped: value }),
      });
      expect(decision.evidenceState).toBe("missing_evidence");
      expect(decision.evidence.groundingSkipped).toBeUndefined();
    }
  });
});
