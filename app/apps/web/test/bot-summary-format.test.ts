import { describe, expect, it } from "vitest";
import { sanitizeBotSummaryDisplay } from "@/components/bots/bot-summary-format";

describe("sanitizeBotSummaryDisplay", () => {
  it("preserves AgentFlow filenames, paths, and code blocks in chat text", () => {
    const sample = [
      "Open AgentFlow.app or edit mobile/ios/AgentFlow.xcodeproj.",
      "```sh",
      "open /Applications/AgentFlow.app",
      "```",
    ].join("\n");
    expect(sanitizeBotSummaryDisplay(sample)).toBe(sample);
  });

  it("replaces standalone codeden with Nara while keeping package scopes", () => {
    expect(
      sanitizeBotSummaryDisplay("codeden 실행 중이며 @codeden/web 및 codeden/pr은 유지됩니다."),
    ).toBe("Nara 실행 중이며 @codeden/web 및 codeden/pr은 유지됩니다.");
  });

  it("preserves AgentFlow.app even on lines that trigger legacy jargon cleanup", () => {
    expect(
      sanitizeBotSummaryDisplay("codeden에서 AgentFlow.app과 AgentFlow.xcodeproj를 확인하세요."),
    ).toBe("Nara에서 AgentFlow.app과 AgentFlow.xcodeproj를 확인하세요.");
  });
});
