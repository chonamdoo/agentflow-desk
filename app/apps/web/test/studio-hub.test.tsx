import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import {
  type StudioDeliverableItem,
  type StudioSessionItem,
  StudioSessionView,
  type StudioVisualEvidenceItem,
} from "@/components/studios/studio-session-view";

const SAFE_PNG_DATA_URL =
  "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+X2dIAAAAASUVORK5CYII=";

const SAMPLE_SESSION: StudioSessionItem = {
  id: "sess-shorts-1",
  studioId: "tpl-shorts-sketch",
  title: "EP.14 편의점 알바 상황극 쇼츠",
  status: "running",
  model: "claude-sonnet-4-6",
  provider: "anthropic",
  effort: "high",
  contextUsedPct: 78,
  activeCount: 2,
  updatedAt: "2026-11-24T11:58:00.000Z",
};

const SAMPLE_EVIDENCE: readonly StudioVisualEvidenceItem[] = [
  {
    id: "ev-1",
    filename: "frame-001.png",
    mimeType: "image/png",
    sizeBytes: 24500,
    sha256: "a".repeat(64),
    src: SAFE_PNG_DATA_URL,
    caption: "전환 컷 육안 확인",
    timestampLabel: "0:05.8",
    gridPosition: 0,
    createdAt: "2026-11-24T11:50:00.000Z",
  },
  {
    id: "ev-2",
    filename: "frame-020.png",
    mimeType: "image/png",
    sizeBytes: 31200,
    sha256: "d".repeat(64),
    src: "/api/studios/tpl-shorts-sketch/evidence/ev-2/content",
    caption: "자막 안전 영역 확인",
    timestampLabel: "34.301s seg 20",
    gridPosition: 1,
    createdAt: "2026-11-24T11:50:30.000Z",
  },
  {
    id: "ev-svg-blocked",
    filename: "malicious.svg",
    mimeType: "image/svg+xml",
    sizeBytes: 512,
    sha256: "b".repeat(64),
    src: "data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=",
    caption: "차단되어야 하는 SVG",
    gridPosition: 2,
    createdAt: "2026-11-24T11:51:00.000Z",
  },
  {
    id: "ev-backslash-blocked",
    filename: "backslash.png",
    mimeType: "image/png",
    sizeBytes: 512,
    sha256: "c".repeat(64),
    src: "/\\evil.example/leak.png",
    caption: "차단되어야 하는 백슬래시 상대 URL",
    gridPosition: 3,
    createdAt: "2026-11-24T11:52:00.000Z",
  },
];

const SAMPLE_DELIVERABLES: readonly StudioDeliverableItem[] = [
  {
    id: "art-spec",
    studioId: "tpl-shorts-sketch",
    sessionId: "sess-shorts-1",
    filename: "기준표.md",
    kind: "criteria",
    mimeType: "text/markdown",
    sizeBytes: 4200,
    sha256: "1".repeat(64),
    verificationStatus: "verified",
    verified: true,
    unverifiedReason: null,
    signOffHistory: [
      {
        decision: "approved",
        reviewer: "namdoo",
        note: "대본 톤 확인",
        artifactSha256: "1".repeat(64),
        signedAt: "2026-11-24T11:40:00.000Z",
        confirmedHuman: true,
      },
    ],
    createdAt: "2026-11-24T11:30:00.000Z",
    updatedAt: "2026-11-24T11:40:00.000Z",
  },
  {
    id: "art-receipt",
    studioId: "tpl-shorts-sketch",
    sessionId: "sess-shorts-1",
    filename: "final_receipt.json",
    kind: "receipt",
    mimeType: "application/json",
    sizeBytes: 1850,
    sha256: "2".repeat(64),
    verificationStatus: "unverified",
    verified: false,
    unverifiedReason: "BGM 저작권 및 추정 조회수 수치 미검증",
    signOffHistory: [],
    createdAt: "2026-11-24T11:45:00.000Z",
    updatedAt: "2026-11-24T11:45:00.000Z",
  },
  {
    id: "art-progress",
    studioId: "tpl-shorts-sketch",
    sessionId: "sess-shorts-1",
    filename: "진행.md",
    kind: "report",
    mimeType: "text/markdown",
    sizeBytes: 910,
    sha256: "4".repeat(64),
    verificationStatus: "verified",
    verified: true,
    unverifiedReason: null,
    signOffHistory: [
      {
        decision: "approved",
        reviewer: "namdoo",
        artifactSha256: "4".repeat(64),
        signedAt: "2026-11-24T11:41:00.000Z",
        confirmedHuman: true,
      },
    ],
    createdAt: "2026-11-24T11:32:00.000Z",
    updatedAt: "2026-11-24T11:41:00.000Z",
  },
  {
    id: "art-history",
    studioId: "tpl-longform-docu",
    filename: "_게시이력.json",
    kind: "history",
    mimeType: "application/json",
    sizeBytes: 980,
    sha256: "3".repeat(64),
    verificationStatus: "recheck_requested",
    verified: false,
    unverifiedReason: "참고 문헌 URL 재검수 필요",
    signOffHistory: [],
    createdAt: "2026-11-24T10:00:00.000Z",
    updatedAt: "2026-11-24T10:30:00.000Z",
  },
];

describe("StudioHub, Recipes Tab, StudioSessionView, and StudioVaultTab", () => {
  it("renders timestamped visual evidence blocking SVG & backslash URLs, two-step human sign-off, pipeline chips, and /bot hints", () => {
    const onSignOff = vi.fn();
    const onSendMessage = vi.fn();
    const onStopSession = vi.fn();
    const onAttachImage = vi.fn();

    render(
      <StudioSessionView
        studioName="스케치·유머 쇼츠"
        session={SAMPLE_SESSION}
        evidence={SAMPLE_EVIDENCE}
        deliverables={SAMPLE_DELIVERABLES.slice(0, 3)}
        onSignOff={onSignOff}
        onSendMessage={onSendMessage}
        onStopSession={onStopSession}
        onAttachImage={onAttachImage}
      />,
    );

    const grid = screen.getByTestId("visual-evidence-grid");
    const renderedImages = within(grid).getAllByRole("img");
    expect(renderedImages).toHaveLength(2);
    expect(renderedImages[0]?.getAttribute("src")).toBe(SAFE_PNG_DATA_URL);
    expect(screen.getByTestId("evidence-timestamp-ev-1").textContent).toBe("0:05.8");
    expect(screen.getByTestId("evidence-timestamp-ev-2").textContent).toBe("34.301s seg 20");
    expect(screen.getByTestId("blocked-evidence-ev-svg-blocked")).toBeTruthy();
    expect(screen.getByTestId("blocked-evidence-ev-backslash-blocked")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "4x2 카드뉴스 그리드" }));
    expect(grid.getAttribute("data-grid-mode")).toBe("cardnews_4x2");

    const banner = screen.getByTestId("unverified-warning-banner");
    expect(banner.textContent).toContain("미검증 / 확인 필요");
    expect(banner.textContent).toContain("BGM 저작권 및 추정 조회수 수치 미검증");

    fireEvent.click(within(banner).getByRole("button", { name: "확인 완료" }));
    const confirmPanel = screen.getByTestId("human-signoff-confirm-panel");
    expect(onSignOff).not.toHaveBeenCalled();

    fireEvent.change(within(confirmPanel).getByLabelText("검수자 이름"), {
      target: { value: "namdoo" },
    });
    fireEvent.change(within(confirmPanel).getByLabelText("검수 메모"), {
      target: { value: "음원 라이선스 직접 확인" },
    });
    fireEvent.click(within(confirmPanel).getByRole("button", { name: "사람 확인 확정" }));
    expect(onSignOff).toHaveBeenCalledWith("art-receipt", {
      decision: "approved",
      reviewer: "namdoo",
      note: "음원 라이선스 직접 확인",
      expectedSha256: "2".repeat(64),
      confirmedHuman: true,
    });

    const chipList = screen.getByTestId("deliverable-chip-list");
    expect(within(chipList).getByRole("button", { name: /기준표\.md/ })).toBeTruthy();
    expect(within(chipList).getByRole("button", { name: /진행\.md/ })).toBeTruthy();
    fireEvent.click(within(chipList).getByRole("button", { name: /final_receipt\.json/ }));
    expect(screen.getByTestId("selected-deliverable-meta").textContent).toContain(
      "final_receipt.json",
    );

    expect(screen.getByTestId("context-window-pill").textContent).toBe("문맥 78%");

    const hints = screen.getByTestId("bot-command-hints");
    fireEvent.click(within(hints).getByRole("button", { name: "/bot run" }));
    const textarea = screen.getByLabelText("스튜디오 지시 입력") as HTMLTextAreaElement;
    expect(textarea.value).toBe("/bot run ");

    const fileInput = screen.getByLabelText("이미지 파일 첨부") as HTMLInputElement;
    const svgFile = new File(["<svg></svg>"], "bad.svg", { type: "image/svg+xml" });
    fireEvent.change(fileInput, { target: { files: [svgFile] } });
    expect(onAttachImage).not.toHaveBeenCalled();
    expect(screen.getByText("PNG, JPEG, WebP 이미지만 첨부할 수 있습니다.")).toBeTruthy();

    const pngFile = new File([new Uint8Array([0x89, 0x50, 0x4e, 0x47])], "cut.png", {
      type: "image/png",
    });
    fireEvent.change(fileInput, { target: { files: [pngFile] } });
    expect(onAttachImage).toHaveBeenCalledWith(pngFile);

    fireEvent.change(textarea, { target: { value: "3번 컷 대사 더 짧게 다듬어줘" } });
    expect(screen.getByRole("button", { name: /^(Stop|답변 멈추기)$/ })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /^(Send|전송)$/ }));
    expect(onSendMessage).toHaveBeenCalledWith({
      text: "3번 컷 대사 더 짧게 다듬어줘",
      model: "claude-sonnet-4-6",
      effort: "high",
    });

    fireEvent.click(screen.getByRole("button", { name: /^(Stop|답변 멈추기)$/ }));
    expect(onStopSession).toHaveBeenCalledWith("sess-shorts-1");
  });

  it("locks composer, bot hints, attachment trigger, Stop/Send, and sign-off controls in readOnly mode", () => {
    const onSignOff = vi.fn();
    const onSendMessage = vi.fn();
    const onStopSession = vi.fn();

    render(
      <StudioSessionView
        studioName="스케치·유머 쇼츠"
        session={SAMPLE_SESSION}
        evidence={SAMPLE_EVIDENCE}
        deliverables={SAMPLE_DELIVERABLES.slice(0, 2)}
        readOnly
        onSignOff={onSignOff}
        onSendMessage={onSendMessage}
        onStopSession={onStopSession}
      />,
    );

    expect(screen.getByTestId("studio-readonly-badge")).toBeTruthy();
    expect((screen.getByLabelText("스튜디오 지시 입력") as HTMLTextAreaElement).disabled).toBe(
      true,
    );
    expect((screen.getByLabelText("모델 선택") as HTMLSelectElement).disabled).toBe(true);
    expect((screen.getByLabelText("추론 강도") as HTMLSelectElement).disabled).toBe(true);
    expect(
      (screen.getByRole("button", { name: /^(이미지 첨부|Attach image)$/ }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    expect((screen.getByRole("button", { name: "/bot run" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect(screen.queryByRole("button", { name: /^(Send|전송)$/ })).toBeNull();
    expect(
      (screen.getByRole("button", { name: /^(Stop|답변 멈추기)$/ }) as HTMLButtonElement).disabled,
    ).toBe(true);
    expect((screen.getByRole("button", { name: "확인 완료" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect(
      (screen.getByRole("button", { name: "재검수 요청" }) as HTMLButtonElement).disabled,
    ).toBe(true);

    fireEvent.click(screen.getByRole("button", { name: "확인 완료" }));
    fireEvent.click(screen.getByRole("button", { name: /^(Stop|답변 멈추기)$/ }));
    expect(onSignOff).not.toHaveBeenCalled();
    expect(onSendMessage).not.toHaveBeenCalled();
    expect(onStopSession).not.toHaveBeenCalled();
  });

  it("hides stale model, effort, and context usage metadata when session status is not_executed", () => {
    const { container } = render(
      <StudioSessionView
        studioName="스케치·유머 쇼츠"
        session={{
          ...SAMPLE_SESSION,
          status: "not_executed",
          model: "claude-sonnet-4-6",
          provider: "anthropic",
          effort: "high",
          contextUsedPct: 78,
        }}
        availableModels={[{ id: "gpt-5", label: "GPT-5", provider: "openai" }]}
        evidence={[]}
        deliverables={[]}
      />,
    );

    expect(screen.getByText("실행되지 않음")).toBeTruthy();
    expect(screen.queryByTestId("context-window-pill")).toBeNull();
    expect(screen.queryByLabelText("모델 선택")).toBeNull();
    expect(screen.queryByLabelText("추론 강도")).toBeNull();
    expect(container.textContent).not.toContain("claude-sonnet-4-6");
    expect(container.textContent).not.toContain("GPT-5");
    expect(container.textContent).not.toContain("문맥 78%");
  });
});
