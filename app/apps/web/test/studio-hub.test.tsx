import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import {
  type StudioBotRecipeCard,
  type StudioCardItem,
  StudioHub,
} from "@/components/studios/studio-hub";
import {
  type StudioDeliverableItem,
  type StudioSessionItem,
  StudioSessionView,
  type StudioVisualEvidenceItem,
} from "@/components/studios/studio-session-view";
import { type StudioVaultEntry, StudioVaultTab } from "@/components/studios/studio-vault-tab";

const FIXED_NOW = new Date("2026-11-24T12:00:00.000Z");

const SAFE_PNG_DATA_URL =
  "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+X2dIAAAAASUVORK5CYII=";

const SAMPLE_STUDIOS: readonly StudioCardItem[] = [
  {
    id: "tpl-shorts-sketch",
    name: "스케치·유머 쇼츠",
    category: "shorts",
    description: "60초 스케치 상황극 쇼츠 대본과 콘택트시트 검수",
    isTemplate: true,
    thumbnailDataUrl: SAFE_PNG_DATA_URL,
    thumbnailPalette: "sunset",
    channelCount: 3,
    activeCount: 2,
    tags: ["쇼츠", "스케치"],
    lastActiveAt: "2026-11-24T11:45:00.000Z",
  },
  {
    id: "tpl-longform-docu",
    name: "롱폼 다큐/해설",
    category: "longform",
    description: "20분 심층 다큐멘터리 팩트체크 기준서 운영",
    isTemplate: true,
    thumbnailDataUrl: null,
    thumbnailPalette: "ocean",
    channelCount: 2,
    activeCount: 0,
    tags: ["롱폼", "다큐"],
    lastActiveAt: "2026-11-24T09:00:00.000Z",
  },
  {
    id: "tpl-blog-cardnews",
    name: "네이버 블로그·카드뉴스",
    category: "blog_cardnews",
    description: "SEO 블로그 원고 및 10장 카드뉴스 시안 제작",
    isTemplate: true,
    thumbnailDataUrl: null,
    thumbnailPalette: "forest",
    channelCount: 4,
    activeCount: 1,
    tags: ["블로그", "카드뉴스"],
    lastActiveAt: "2026-11-24T11:55:00.000Z",
  },
  {
    id: "tpl-research-ops",
    name: "리서치·기획 운영",
    category: "research_ops",
    description: "시장 조사 및 운영 매뉴얼 검증 본부",
    isTemplate: true,
    thumbnailDataUrl: null,
    thumbnailPalette: "slate",
    channelCount: 2,
    activeCount: 0,
    tags: ["리서치", "운영"],
    lastActiveAt: "2026-11-23T12:00:00.000Z",
  },
];

const SAMPLE_RECIPES: readonly StudioBotRecipeCard[] = [
  {
    id: "shorts-video-qa",
    name: "쇼츠·릴스 영상 렌더 & 프레임 QA",
    category: "shorts",
    description: "타임스탬프 프레임 육안 검수 및 재렌더 파이프라인",
    targetPlatforms: ["youtube_shorts", "instagram", "tiktok"],
    locales: ["ko", "en"],
    pipelineStages: ["스카우트", "대본", "렌더", "프레임 육안 QA"],
    artifactFilenames: ["기준표.md", "진행.md", "final_receipt.json"],
    qaChecks: ["타임스탬프 콘택트시트 검수"],
    isBuiltIn: true,
  },
  {
    id: "animation-recipe-multilingual",
    name: "애니메이션 스토리보드 & 다국어 로컬라이징",
    category: "shorts",
    description: "한·일 다국어 계정용 스토리보드 및 자막 로컬라이징",
    targetPlatforms: ["youtube_shorts", "instagram", "x"],
    locales: ["ko", "ja", "en"],
    pipelineStages: ["컨셉", "스토리보드", "다국어 현지화"],
    artifactFilenames: ["기준표.md", "진행.md", "_게시이력.json"],
    qaChecks: ["한·일 자막 어조 확인"],
    isBuiltIn: true,
  },
  {
    id: "sns-cardnews-carousel",
    name: "인스타·스레드·틱톡 카드뉴스 4x2 캐러셀",
    category: "sns_marketing",
    description: "4x2 슬라이드 그리드와 라이선스 미검증 게이트",
    targetPlatforms: ["instagram", "threads", "tiktok"],
    locales: ["ko"],
    pipelineStages: ["주제", "4x2 그리드", "라이선스 검수"],
    artifactFilenames: ["기준표.md", "_게시이력.json", "final_receipt.json"],
    qaChecks: ["외부 사진 라이선스 원문 확인"],
    isBuiltIn: true,
  },
];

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

const SECOND_SESSION: StudioSessionItem = {
  id: "sess-shorts-2",
  studioId: "tpl-shorts-sketch",
  title: "EP.15 카페 진상 손님 리액션",
  status: "idle",
  model: "gpt-5.4",
  provider: "openai",
  effort: "low",
  contextUsedPct: 24,
  activeCount: 0,
  updatedAt: "2026-11-24T11:30:00.000Z",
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

const SAMPLE_VAULT_ENTRIES: readonly StudioVaultEntry[] = [
  {
    deliverable: SAMPLE_DELIVERABLES[0] as StudioDeliverableItem,
    studioName: "스케치·유머 쇼츠",
    studioCategory: "shorts",
  },
  {
    deliverable: SAMPLE_DELIVERABLES[1] as StudioDeliverableItem,
    studioName: "스케치·유머 쇼츠",
    studioCategory: "shorts",
  },
  {
    deliverable: SAMPLE_DELIVERABLES[2] as StudioDeliverableItem,
    studioName: "스케치·유머 쇼츠",
    studioCategory: "shorts",
  },
  {
    deliverable: SAMPLE_DELIVERABLES[3] as StudioDeliverableItem,
    studioName: "롱폼 다큐/해설",
    studioCategory: "longform",
  },
];

describe("StudioHub, Recipes Tab, StudioSessionView, and StudioVaultTab", () => {
  it("renders 5 top nav tabs, category pills with live counts, search filtering, active badges, and recipe catalog", () => {
    const onCloneRecipe = vi.fn();
    const onCreateFromRecipe = vi.fn();

    render(
      <StudioHub
        studios={SAMPLE_STUDIOS}
        recipes={SAMPLE_RECIPES}
        sessionsByStudio={{ "tpl-shorts-sketch": [SAMPLE_SESSION, SECOND_SESSION] }}
        evidenceBySession={{ "sess-shorts-1": SAMPLE_EVIDENCE }}
        deliverables={SAMPLE_VAULT_ENTRIES}
        now={FIXED_NOW}
        onCloneRecipe={onCloneRecipe}
        onCreateFromRecipe={onCreateFromRecipe}
      />,
    );

    const tablist = screen.getByRole("tablist", { name: "스튜디오 상위 탐색" });
    expect(within(tablist).getByRole("tab", { name: "스튜디오" })).toBeTruthy();
    expect(within(tablist).getByRole("tab", { name: "레시피" })).toBeTruthy();
    expect(within(tablist).getByRole("tab", { name: "세션" })).toBeTruthy();
    expect(within(tablist).getByRole("tab", { name: "창고" })).toBeTruthy();
    expect(within(tablist).getByRole("tab", { name: "본부" })).toBeTruthy();

    const filterGroup = screen.getByRole("group", { name: "스튜디오 카테고리 필터" });
    expect(within(filterGroup).getByRole("button", { name: /전체\s*4/ })).toBeTruthy();
    expect(within(filterGroup).getByRole("button", { name: /쇼츠\s*1/ })).toBeTruthy();
    expect(within(filterGroup).getByRole("button", { name: /롱폼\s*1/ })).toBeTruthy();
    expect(within(filterGroup).getByRole("button", { name: /카드뉴스·블로그\s*1/ })).toBeTruthy();
    expect(within(filterGroup).getByRole("button", { name: /리서치·운영\s*1/ })).toBeTruthy();
    expect(within(filterGroup).getByRole("button", { name: /진행 중\s*2/ })).toBeTruthy();

    expect(screen.getByTestId("studio-active-badge-tpl-shorts-sketch").textContent).toContain(
      "진행 중 2",
    );
    expect(screen.getByTestId("studio-active-badge-tpl-blog-cardnews").textContent).toContain(
      "진행 중 1",
    );
    expect(screen.queryByTestId("studio-active-badge-tpl-longform-docu")).toBeNull();
    expect(screen.getByText("채널 3개")).toBeTruthy();
    expect(screen.getByText("15분 전")).toBeTruthy();

    fireEvent.click(within(filterGroup).getByRole("button", { name: /진행 중\s*2/ }));
    expect(screen.getByTestId("studio-card-tpl-shorts-sketch")).toBeTruthy();
    expect(screen.queryByTestId("studio-card-tpl-longform-docu")).toBeNull();

    fireEvent.click(within(filterGroup).getByRole("button", { name: /전체\s*4/ }));
    const searchInput = screen.getByPlaceholderText("카테고리·채널·설명으로 찾기");
    fireEvent.change(searchInput, { target: { value: "팩트체크" } });
    expect(screen.getByTestId("studio-card-tpl-longform-docu")).toBeTruthy();
    expect(screen.queryByTestId("studio-card-tpl-shorts-sketch")).toBeNull();

    fireEvent.click(within(tablist).getByRole("tab", { name: "레시피" }));
    expect(screen.getByTestId("studio-recipes-tab")).toBeTruthy();
    expect(screen.getByTestId("recipe-card-shorts-video-qa")).toBeTruthy();
    expect(screen.getByTestId("recipe-card-animation-recipe-multilingual")).toBeTruthy();

    fireEvent.change(screen.getByLabelText("레시피 로캘"), { target: { value: "ja" } });
    expect(screen.getByTestId("recipe-card-animation-recipe-multilingual")).toBeTruthy();
    expect(screen.queryByTestId("recipe-card-shorts-video-qa")).toBeNull();

    const jpCard = screen.getByTestId("recipe-card-animation-recipe-multilingual");
    fireEvent.click(within(jpCard).getByRole("button", { name: /복제·커스터마이즈/ }));
    expect(onCloneRecipe).toHaveBeenCalledWith("animation-recipe-multilingual");
    fireEvent.click(within(jpCard).getByRole("button", { name: /이 레시피로 스튜디오 만들기/ }));
    expect(onCreateFromRecipe).toHaveBeenCalledWith("animation-recipe-multilingual");

    fireEvent.click(within(tablist).getByRole("tab", { name: "세션" }));
    const textarea = screen.getByLabelText("스튜디오 지시 입력") as HTMLTextAreaElement;
    fireEvent.change(textarea, { target: { value: "임시 초안" } });
    expect(textarea.value).toBe("임시 초안");

    fireEvent.click(screen.getByRole("button", { name: SECOND_SESSION.title }));
    expect((screen.getByLabelText("스튜디오 지시 입력") as HTMLTextAreaElement).value).toBe("");
    expect(screen.getByTestId("context-window-pill").textContent).toBe("문맥 24%");
  });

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

  it("filters deliverables across studios in StudioVaultTab, clears pending sign-off on filter change, and inspects safe metadata", () => {
    const onSignOff = vi.fn();
    render(<StudioVaultTab entries={SAMPLE_VAULT_ENTRIES} onSignOff={onSignOff} />);

    expect(screen.getByTestId("studio-vault-tab")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /final_receipt\.json/ }));
    fireEvent.click(screen.getByRole("button", { name: "확인 완료" }));
    expect(screen.getByTestId("vault-signoff-confirm-panel").textContent).toContain(
      "final_receipt.json",
    );

    const filterButtons = screen.getAllByRole("button", { name: "재검수 요청" });
    fireEvent.click(filterButtons[0] as HTMLElement);
    expect(screen.queryByTestId("vault-signoff-confirm-panel")).toBeNull();
    const inspector = screen.getByTestId("vault-metadata-inspector");
    expect(inspector.textContent).toContain("_게시이력.json");
    expect(inspector.textContent).toContain("참고 문헌 URL 재검수 필요");
    expect(inspector.textContent).toContain("3".repeat(64));
    expect(onSignOff).not.toHaveBeenCalled();
  });

  it("wires backup, bot command, recipe import actions, keyboard tab navigation, and fail-closed bot command disabling", () => {
    const onOpenBackup = vi.fn();
    const onOpenBotCommand = vi.fn();
    const onImportRecipe = vi.fn();

    render(
      <StudioHub
        studios={SAMPLE_STUDIOS}
        recipes={SAMPLE_RECIPES}
        canRunBotCommand={false}
        onOpenBackup={onOpenBackup}
        onOpenBotCommand={onOpenBotCommand}
        onImportRecipe={onImportRecipe}
      />,
    );

    const backupBtn = screen.getByTestId("studio-open-backup-btn");
    const commandBtn = screen.getByTestId("studio-open-command-btn") as HTMLButtonElement;
    expect(commandBtn.disabled).toBe(true);

    fireEvent.click(backupBtn);
    expect(onOpenBackup).toHaveBeenCalledTimes(1);
    fireEvent.click(commandBtn);
    expect(onOpenBotCommand).not.toHaveBeenCalled();

    const studiosTab = screen.getByRole("tab", { name: "스튜디오" });
    fireEvent.keyDown(studiosTab, { key: "ArrowRight" });
    expect(screen.getByTestId("studio-recipes-tab")).toBeTruthy();

    fireEvent.click(screen.getByTestId("studio-import-recipe-btn"));
    expect(onImportRecipe).toHaveBeenCalledTimes(1);
  });

  it("disables session sign-off and composer controls fail-closed when handlers are undefined and syncs controlled activeTab", () => {
    const { rerender } = render(
      <StudioHub
        studios={SAMPLE_STUDIOS}
        recipes={SAMPLE_RECIPES}
        sessionsByStudio={{ "tpl-shorts-sketch": [SAMPLE_SESSION] }}
        deliverables={SAMPLE_VAULT_ENTRIES}
        activeTab="sessions"
        canRunBotCommand={false}
      />,
    );

    const banner = screen.getByTestId("unverified-warning-banner");
    expect(
      (within(banner).getByRole("button", { name: "확인 완료" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    expect((screen.getByLabelText("스튜디오 지시 입력") as HTMLTextAreaElement).disabled).toBe(
      true,
    );
    expect(screen.queryByRole("button", { name: /^(Send|전송)$/ })).toBeNull();
    expect(
      (screen.getByRole("button", { name: /^(Stop|답변 멈추기)$/ }) as HTMLButtonElement).disabled,
    ).toBe(true);

    rerender(
      <StudioHub
        studios={SAMPLE_STUDIOS}
        recipes={SAMPLE_RECIPES}
        sessionsByStudio={{ "tpl-shorts-sketch": [SAMPLE_SESSION] }}
        deliverables={SAMPLE_VAULT_ENTRIES}
        activeTab="vault"
        canRunBotCommand={false}
      />,
    );

    expect(screen.getByTestId("studio-vault-tab")).toBeTruthy();
  });
});
