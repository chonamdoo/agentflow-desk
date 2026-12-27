import { screen } from "@testing-library/react";
import { beforeEach, expect, it } from "vitest";
import { RiskBriefingCard } from "@/components/workbench/risk-briefing-card";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

beforeEach(() => {
  useLocaleStore.getState().setLanguage("ko");
});

it("keeps every reason readable, including ones it has no words for", () => {
  renderWithClient(
    <RiskBriefingCard
      briefing={{
        schema: 1,
        riskTier: "human_required",
        hardestToUndoPaths: [
          { path: "LICENSE", reason: "legal_notice_path" },
          { path: "ops/run", reason: "human_required_path" },
        ],
        hardestToUndoTotalCount: 2,
        diffIncomplete: false,
        verifiedScope: [],
        unverifiedScope: ["superseded_by_retry", "limit_reached", "stopped", "no_progress"].map(
          (reason) => ({ status: "not_run", reason }),
        ),
        verifiedTruncated: false,
        unverifiedTruncated: false,
      }}
    />,
  );
  const text = screen.getByTestId("diff-risk-briefing").textContent;
  for (const words of [
    "라이선스·고지",
    "사람 확인 지정",
    "다시 시도한 검사로 대체됐어요",
    "검사 횟수 한도에 닿았어요",
    "검사를 멈췄어요",
    "기타 사유 (no_progress)",
  ]) {
    expect(text).toContain(words);
  }
});
