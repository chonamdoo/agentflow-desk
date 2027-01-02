import { screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { RiskBriefingCard } from "@/components/workbench/risk-briefing-card";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

it.each(["ko", "en"] as const)("keeps every reason readable in %s", (locale) => {
  useLocaleStore.getState().setLanguage(locale);
  renderWithClient(
    <RiskBriefingCard
      briefing={{
        schema: 1,
        riskTier: "human_required",
        hardestToUndoPaths: [
          { path: "LICENSE", reason: "legal_notice_path" },
          { path: "ops/run", reason: "human_required_path" },
          { path: "archive/notes.md", reason: "deleted_path" },
          { path: "next", reason: "future_reason" },
        ],
        hardestToUndoTotalCount: 4,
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
  expect(text).toContain("archive/notes.md");
  expect(text).toContain("future_reason");
  expect(text).not.toContain("deleted_path");
  expect(text).toContain(locale === "ko" ? "삭제된 파일" : "Deleted file");
  const reasons =
    locale === "ko"
      ? [
          "라이선스·고지",
          "사람 확인 지정",
          "다시 시도한 검사로 대체됐어요",
          "검사 횟수 한도에 닿았어요",
          "검사를 멈췄어요",
          "기타 사유 (no_progress)",
        ]
      : [
          "License or notice",
          "Marked for a person",
          "Replaced by a retried check",
          "Check limit reached",
          "Checks were stopped",
          "Other reason (no_progress)",
        ];
  for (const words of reasons) expect(text).toContain(words);
});
