import { describe, expect, it } from "vitest";
import { sanitizeBotSummaryDisplay } from "@/components/bots/bot-summary-format";

describe("sanitizeBotSummaryDisplay", () => {
  it("sanitizes legacy Owner confirmation required (L0) with project tag into clean Korean", () => {
    expect(
      sanitizeBotSummaryDisplay(
        "Owner confirmation required (L0): Run migration script [project: proj_abc123]",
      ),
    ).toBe("실행 전 확인이 필요합니다 · Run migration script");
  });

  it("removes L0, af, and project tags from legacy Korean delegation summary", () => {
    const result = sanitizeBotSummaryDisplay(
      'Owner confirmation required (L0): "저장소를 읽기 전용으로 점검하고 af에 위임할 작업 요약과 수락 기준을 작성해 주세요." [project: 299774561c21]',
    );
    expect(result).toBe(
      '실행 전 확인이 필요합니다 · "저장소를 읽기 전용으로 점검하고 프로젝트에 맡길 작업 요약과 수락 기준을 작성해 주세요."',
    );
    expect(result).not.toMatch(/L[0-3]/);
    expect(result).not.toMatch(/\baf\b/i);
    expect(result).not.toContain("[project:");
  });

  it("cleans legacy af_delegate, run.done, and tier tokens from bot descriptions", () => {
    const result = sanitizeBotSummaryDisplay(
      "L0 모드로 af_delegate 호출 후 run.done 검증된 결과만 표시합니다.",
    );
    expect(result).not.toMatch(/L[0-3]/);
    expect(result).not.toContain("af_delegate");
    expect(result).not.toContain("run.done");
    expect(result).toContain("작업 맡기기");
    expect(result).toContain("완료 검증");
  });

  it("handles empty detail after stripping legacy prefix and project tag", () => {
    expect(
      sanitizeBotSummaryDisplay("Owner confirmation required (L0): [project: proj_abc123]"),
    ).toBe("실행 전 확인이 필요합니다");
  });

  it("handles higher tier numbers and multiline summaries", () => {
    const raw =
      "Owner confirmation required (L1): Send summary email [project: core]\n다음 단계로 진행합니다.";
    expect(sanitizeBotSummaryDisplay(raw)).toBe(
      "실행 전 확인이 필요합니다 · Send summary email\n다음 단계로 진행합니다.",
    );
  });

  it("shows the old product name as Nara and leaves folder names alone", () => {
    expect(sanitizeBotSummaryDisplay("AgentFlow Desk가 ~/AgentFlow 폴더를 점검합니다.")).toBe(
      "Nara가 ~/AgentFlow 폴더를 점검합니다.",
    );
  });

  it("leaves non-legacy summaries untouched", () => {
    const text = "PR #42 테스트 결과를 정리했습니다.";
    expect(sanitizeBotSummaryDisplay(text)).toBe(text);
  });
});
