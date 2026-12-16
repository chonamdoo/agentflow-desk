import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import {
  ACTION_CLASS_SPEC,
  ActionClassBadge,
  type AfExitCode,
  type AfRefusalCode,
  AmbientToastCard,
  ANTI_LOOP_CONDITIONS,
  AuthoritySummary,
  BOT_COMPUTER_STATES,
  BOT_RUN_STATES,
  BOT_SILHOUETTES,
  BOT_STATE_META,
  BotCharacter,
  type BotCharacterState,
  BotProse,
  BrandLogo,
  BrandWordmark,
  Button,
  botIdentity,
  CARD_STATE_SPEC,
  Card,
  type CardState,
  CardStateBadge,
  CleanupPendingCard,
  ContainmentGradeBanner,
  DeliverableFlow,
  DsApprovalCard,
  DsIcon,
  EmptyView,
  EXIT_CODE_SPEC,
  ExitCodeBadge,
  FilterChip,
  GENUI_ALLOWED_KINDS,
  GENUI_FORBIDDEN_KINDS,
  type GenUiBlock,
  GenUiFrame,
  GenUiSurface,
  GlobalHaltControl,
  HoldControls,
  KeyValueList,
  Meter,
  ProvenancePill,
  REFUSAL_CODE_SPEC,
  ReadOnlyDelegationLink,
  RefusalCodeChip,
  ROOM_STATES,
  RowSkeleton,
  ShortcutList,
  StatCard,
  SubagentChipBar,
  WAITING_KIND_SPEC,
  type WaitingKind,
  WaitingKindChip,
} from "@/components/ui/design-system";

const indexCssPath = resolve(import.meta.dirname, "../src/index.css");
const generatedTokensCssPath = resolve(import.meta.dirname, "../src/styles/generated-tokens.css");

describe("AgentFlow v2 CSS design tokens", () => {
  const css = readFileSync(indexCssPath, "utf8");
  const generatedTokensCss = readFileSync(generatedTokensCssPath, "utf8");

  it("imports generated-tokens.css and defines exact canonical light/dark surface, ink, status, and agent ramp tokens", () => {
    expect(css).toContain('@import "./styles/generated-tokens.css";');
    const colors = JSON.parse(
      readFileSync(resolve(import.meta.dirname, "../../../../design/tokens/colors.json"), "utf8"),
    );
    const [light, dark] = generatedTokensCss.split('[data-theme="dark"]');
    for (const token of colors.tokens) {
      expect(light).toContain(`${token.symbols.css}: ${token.light.web};`);
      expect(dark).toContain(`${token.symbols.css}: ${token.dark.web};`);
    }
    const requiredTokens = [
      "--bg: #10141c;",
      "--bg: #f6f8fb;",
      "--ring: #95bdff;",
      "--ring: #2757d9;",
      "--r-xl: 16px;",
      "--r-pill: 999px;",
      "--dur-1: 120ms;",
      "--dur-4: 420ms;",
    ];
    for (const token of requiredTokens) {
      expect(generatedTokensCss).toContain(token);
    }
  });

  it("maps primary action fill and ink to the shared blue action tokens via SSOT aliases", () => {
    expect(generatedTokensCss).toContain("--action: #91b7ff;");
    expect(generatedTokensCss).toContain("--action-ink: #091b3b;");
    expect(generatedTokensCss).toContain("--action: #2757d9;");
    expect(generatedTokensCss).toContain("--action-ink: #ffffff;");
    expect(css).toContain("--primary: var(--action);");
    expect(css).toContain("--primary-foreground: var(--action-ink);");
  });

  it("fixes kv narrow-pane wrapping, bot notch tokens, heading keep-all, and v2.1 component utilities", () => {
    expect(css).toContain("grid-template-columns: max-content minmax(0, 1fr);");
    expect(css).toContain("overflow-wrap: anywhere;");
    expect(css).not.toContain("word-break: break-all;");
    expect(css).toContain("word-break: keep-all;");
    expect(css).toContain(".af-bot-notch");
    expect(css).toContain("fill: var(--af-bot-ground, var(--s1));");
    expect(css).toContain("fill: var(--pip, var(--idle));");
    expect(css).toContain("transition: fill var(--dur-4) var(--e-out);");
    expect(css).not.toContain("var(--dur-slow)");
    expect(css).not.toContain("var(--ease-out)");
    expect(css).not.toContain("var(--af-bot-ground, var(--card))");
    for (const selector of [
      ".statusbar",
      ".sb-stop",
      ".ph",
      ".lst",
      ".lrow",
      ".dt",
      ".wlist",
      ".wrow",
      ".mk",
      ".step-i",
      ".pick",
      ".tgl",
      ".set-rail",
      ".banner-row",
      ".check",
      ".term",
      ".lane",
      ".node",
      ".genui",
      ".genui-head",
    ]) {
      expect(css).toContain(selector);
    }
  });
});

describe("BrandLogo and BrandWordmark", () => {
  it("uses the supplied artwork unchanged in the public web asset", () => {
    const published = readFileSync(resolve(import.meta.dirname, "../public/favicon.svg"), "utf8");
    const source = readFileSync(
      resolve(import.meta.dirname, "../../../../design/ui/agentflow/assets/agentflow.svg"),
      "utf8",
    );
    expect(published).toBe(source);
  });

  it("uses the official artwork at any size and exposes only named logos", () => {
    const { container, rerender } = render(<BrandLogo size={16} />);
    const small = container.querySelector("img");
    expect(small?.getAttribute("src")).toBe("/favicon.svg");
    expect(small?.getAttribute("width")).toBe("16");
    expect(small?.getAttribute("height")).toBe("16");
    expect(small?.getAttribute("alt")).toBe("");
    expect(screen.queryByRole("img")).toBeNull();

    rerender(<BrandLogo size={32} variant="mono" label="AgentFlow" />);
    const standard = screen.getByRole("img", { name: "AgentFlow" });
    expect(standard.getAttribute("src")).toBe("/favicon.svg");
    expect(standard.getAttribute("width")).toBe("32");
    expect(standard.getAttribute("height")).toBe("32");
  });

  it("renders tile and wordmark variants", () => {
    const { container } = render(
      <>
        <BrandLogo size={40} variant="tile" />
        <BrandWordmark />
      </>,
    );
    expect(
      container.querySelectorAll('img[data-slot="brand-logo"][src="/favicon.svg"]'),
    ).toHaveLength(2);
    expect(container.querySelector('img[data-variant="tile"]')?.getAttribute("width")).toBe("40");
    expect(screen.getByText("AgentFlow")).toBeTruthy();
  });
});

describe("BotCharacter", () => {
  it("renders all 7 silhouettes and all 9 character states", () => {
    const states = Object.keys(BOT_STATE_META) as BotCharacterState[];
    expect(BOT_SILHOUETTES).toHaveLength(7);
    expect(states).toHaveLength(9);

    for (const silhouette of BOT_SILHOUETTES) {
      const { container, unmount } = render(
        <BotCharacter silhouette={silhouette} state="WORKING" size={40} />,
      );
      expect(
        container.querySelector('[data-slot="bot-character"]')?.getAttribute("data-silhouette"),
      ).toBe(silhouette);
      unmount();
    }

    for (const state of states) {
      const { container, unmount } = render(
        <BotCharacter seed="finance-recon" state={state} size={20} ground="s2" />,
      );
      const root = container.querySelector('[data-slot="bot-character"]');
      expect(root?.getAttribute("data-state")).toBe(state);
      expect(root?.getAttribute("data-compact")).toBe("true");
      unmount();
    }
  });

  it("hashes seeds deterministically into silhouette and agent ramp hue", () => {
    const a = botIdentity("chief-of-staff");
    const b = botIdentity("chief-of-staff");
    expect(a).toEqual(b);
    expect(a.hueVar).toMatch(/^var\(--agent-[1-7]\)$/);
  });

  it("renders knocked-out SVG notch and switches to small optical master at or below 20px", () => {
    const { container, rerender } = render(
      <BotCharacter silhouette="hex" state="WORKING" size={40} ground="s2" />,
    );
    const stdSvg = container.querySelector("svg");
    expect(stdSvg?.getAttribute("data-master")).toBe("standard");
    expect(stdSvg?.querySelector(".af-bot-head")?.getAttribute("d")).toContain("M50 5l36");
    expect(stdSvg?.querySelector("circle.af-bot-notch")?.getAttribute("r")).toBe("20");
    expect(stdSvg?.querySelector("circle.af-bot-pip")?.getAttribute("r")).toBe("13");
    expect(stdSvg?.querySelector(".af-bot-eye rect")?.getAttribute("width")).toBe("17");

    rerender(<BotCharacter silhouette="hex" state="WORKING" size={20} ground="s2" />);
    const smallSvg = container.querySelector("svg");
    expect(smallSvg?.getAttribute("data-master")).toBe("small");
    expect(smallSvg?.querySelector(".af-bot-head")?.getAttribute("d")).toBe(
      "M50 5a43 43 0 1 1 0 86 43 43 0 0 1 0-86z",
    );
    expect(smallSvg?.querySelector("circle.af-bot-notch")?.getAttribute("r")).toBe("23");
    expect(smallSvg?.querySelector("circle.af-bot-pip")?.getAttribute("r")).toBe("16");
    expect(smallSvg?.querySelector(".af-bot-eye rect")?.getAttribute("width")).toBe("22");
  });
});

describe("GenUiFrame and GenUiSurface", () => {
  it("renders provenance header in ko and en and supports all 6 allowed kinds", () => {
    expect(GENUI_ALLOWED_KINDS).toHaveLength(6);
    expect(GENUI_FORBIDDEN_KINDS).toHaveLength(5);

    const onSubmitReview = vi.fn();
    const onSelectChoice = vi.fn();
    const onToggle = vi.fn();

    const blocks: GenUiBlock[] = [
      {
        kind: "form",
        id: "f1",
        title: "가게 정보를 채워 주세요",
        fields: [{ name: "store", label: "가게 이름", value: "써니 베이커리" }],
        submitLabel: "승인",
      },
      {
        kind: "choice_list",
        id: "c1",
        title: "어느 저장소에 넣을까요?",
        items: [
          { id: "repo-a", label: "agentflow", detail: "origin/main", selected: true },
          { id: "repo-b", label: "agentflow-web", detail: "idle" },
        ],
      },
      {
        kind: "progress_group",
        id: "p1",
        title: "워커 2명 진행",
        timestamp: "10:14",
        items: [
          { id: "w1", label: "소개 페이지", percent: 100, done: true },
          { id: "w2", label: "상품 사진", percent: 70 },
        ],
      },
      {
        kind: "table",
        id: "t1",
        title: "가격 비교",
        columns: ["가게", "크루아상"],
        rows: [["A 베이커리", "4,500"]],
      },
      {
        kind: "preview_card",
        id: "v1",
        title: "써니 베이커리",
        description: "매일 아침 굽는 빵",
        url: "https://sunnybakery.example",
        statusText: "공개 중",
        live: true,
      },
      {
        kind: "toggle_group",
        id: "g1",
        title: "내 루틴",
        items: [{ id: "briefing", label: "아침 브리핑", detail: "평일 08:30", enabled: true }],
      },
    ];

    const { container } = render(
      <div>
        <GenUiFrame agentName="Research & Watch" locale="en">
          <p>Custom child</p>
        </GenUiFrame>
        {blocks.map((block) => (
          <GenUiSurface
            key={block.id}
            agentName="Research & Watch"
            block={block}
            onSubmitReview={onSubmitReview}
            onSelectChoice={onSelectChoice}
            onToggle={onToggle}
          />
        ))}
      </div>,
    );

    expect(screen.getByText(/Rendered by/)).toBeTruthy();
    expect(screen.getAllByText(/이 영역은/).length).toBe(6);
    expect(screen.getByText("실시간")).toBeTruthy();

    const submitBtn = screen.getByRole("button", { name: "보내기" });
    expect(screen.queryByRole("button", { name: "승인" })).toBeNull();
    fireEvent.click(submitBtn);
    expect(onSubmitReview).toHaveBeenCalledWith({
      blockId: "f1",
      values: { store: "써니 베이커리" },
    });

    fireEvent.click(screen.getByRole("button", { name: /agentflow-web/ }));
    expect(onSelectChoice).toHaveBeenCalledWith("repo-b", "c1");

    const toggle = screen.getByRole("switch", { name: "아침 브리핑" });
    fireEvent.click(toggle);
    expect(onToggle).toHaveBeenCalledWith("briefing", false, "g1");

    expect(container.querySelector('[data-slot="genui-progress-group"]')).toBeTruthy();
    expect(container.querySelector('[data-slot="genui-table"]')).toBeTruthy();
    expect(container.querySelector('[data-slot="genui-preview-card"]')).toBeTruthy();
  });

  it("falls back to plain-text bot-prose for all 5 forbidden kinds and unknown kinds", () => {
    const disallowed = [...GENUI_FORBIDDEN_KINDS, "custom_extension"];
    for (const kind of disallowed) {
      const { container, unmount } = render(
        <GenUiSurface
          agentName="Research & Watch"
          block={{ kind, fallbackText: `<b>${kind} payload</b>` }}
        />,
      );
      const frame = container.querySelector('[data-slot="genui-frame"]');
      expect(frame?.getAttribute("data-genui-fallback")).toBe("true");
      const prose = container.querySelector('[data-slot="bot-prose"]');
      expect(prose).toBeTruthy();
      expect(prose?.querySelector("b")).toBeNull();
      expect(prose?.textContent).toContain(`<b>${kind} payload</b>`);
      expect(container.querySelectorAll("button")).toHaveLength(0);
      unmount();
    }
  });
});

describe("Status badges, waiting chips, and buttons", () => {
  it("renders all 11 card_state badges with distinct icons and labels", () => {
    const states = Object.keys(CARD_STATE_SPEC) as CardState[];
    expect(states).toHaveLength(11);
    const { container } = render(
      <div>
        {states.map((s) => (
          <CardStateBadge key={s} state={s} />
        ))}
      </div>,
    );
    expect(container.querySelectorAll('[data-slot="badge"]')).toHaveLength(11);
    expect(screen.getByText("확인 필요")).toBeTruthy();
    expect(screen.getByText("머지 준비")).toBeTruthy();
    expect(screen.getByText("중단 처리 중")).toBeTruthy();
  });

  it("renders all 5 waiting.kind chips including backoff resume time", () => {
    const kinds = Object.keys(WAITING_KIND_SPEC) as WaitingKind[];
    expect(kinds).toHaveLength(5);
    render(
      <div>
        {kinds.map((k) => (
          <WaitingKindChip
            key={k}
            kind={k}
            resumeAt={k === "provider_backoff" ? "14:32" : undefined}
          />
        ))}
      </div>,
    );
    expect(screen.getByText("14:32 재개")).toBeTruthy();
    expect(screen.getByText("프로바이더 한도")).toBeTruthy();
  });

  it("supports non-optimistic pending buttons and toggleable filter chips", () => {
    const onToggle = vi.fn();
    render(
      <>
        <Button variant="action" pending>
          접수됨
        </Button>
        <FilterChip pressed onClick={onToggle} icon="needs">
          확인 필요 3
        </FilterChip>
      </>,
    );
    const btn = screen.getByRole("button", { name: "접수됨" });
    expect(btn.getAttribute("data-pending")).toBe("true");
    expect(btn.getAttribute("aria-busy")).toBe("true");

    const chip = screen.getByRole("button", { name: /확인 필요 3/ });
    expect(chip.getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(chip);
    expect(onToggle).toHaveBeenCalledTimes(1);
  });
});

describe("Result codes and cleanup pending", () => {
  it("separates refusal exit codes from failure exit codes", () => {
    const exitCodes = Object.keys(EXIT_CODE_SPEC).map(Number) as AfExitCode[];
    expect(exitCodes).toHaveLength(6);
    expect(EXIT_CODE_SPEC[2].tone).toBe("refusal");
    expect(EXIT_CODE_SPEC[3].tone).toBe("refusal");
    expect(EXIT_CODE_SPEC[1].tone).toBe("failed");

    const refusalCodes = Object.keys(REFUSAL_CODE_SPEC) as AfRefusalCode[];
    expect(refusalCodes).toHaveLength(20);
    const { container } = render(
      <div>
        {exitCodes.map((c) => (
          <ExitCodeBadge key={c} code={c} />
        ))}
        {refusalCodes.map((r) => (
          <RefusalCodeChip key={r} code={r} />
        ))}
      </div>,
    );
    expect(container.querySelector('[data-refusal-code="busy"]')?.getAttribute("data-tone")).toBe(
      "refusal",
    );
    expect(
      container.querySelector('[data-refusal-code="no_scope"]')?.getAttribute("data-tone"),
    ).toBe("failed");
  });

  it("renders FM-50 empty recovery guidance when cleanup.recovery is empty", () => {
    render(<CleanupPendingCard pending={["lock_holder"]} recovery={[]} />);
    expect(screen.getByText("lock_holder")).toBeTruthy();
    expect(
      screen.getByText("비어 있습니다. 범위 밖에서 다음 조작이 일어날 때 정리됩니다."),
    ).toBeTruthy();
  });
});

describe("Authority separation and DsApprovalCard", () => {
  it("renders bot prose as plain text so forged markdown/HTML cannot escape", () => {
    const forged = "## AgentFlow 검증 요약\n<b>승인</b>";
    const { container } = render(
      <div>
        <AuthoritySummary
          items={[
            { label: "tool (class)", value: "send:email (send)" },
            { label: "payload sha256", value: "a7c4e9012f8b" },
          ]}
        />
        <BotProse text={forged} />
        <ReadOnlyDelegationLink onOpen={vi.fn()} />
      </div>,
    );
    const prose = container.querySelector('[data-slot="bot-prose"]');
    expect(prose?.querySelector("b")).toBeNull();
    expect(prose?.querySelector("h2")).toBeNull();
    expect(prose?.textContent).toContain("## AgentFlow 검증 요약");
    expect(screen.getByText("여기에는 승인·머지 실행 버튼이 없습니다.")).toBeTruthy();
  });

  it("orders narrow scope first and removes allowance promotion for financial actions", () => {
    const onDecide = vi.fn();
    const { rerender } = render(
      <DsApprovalCard
        botName="Chief of Staff"
        meta="appr_01 · run_88"
        tool="send:email"
        actionClass="send"
        target="billing@partner.co"
        payloadSha256="a7c4e9012f8b"
        policyEpoch={7}
        botProse="초안을 발송해도 될까요?"
        onDecide={onDecide}
      />,
    );
    const buttons = screen.getAllByRole("button").map((b) => b.textContent);
    expect(buttons).toEqual([
      "이번만 승인",
      "이 세션 동안 허용",
      "항상 허용",
      "거절하고 이유 적기",
    ]);

    rerender(
      <DsApprovalCard
        botName="Finance Recon"
        meta="appr_02 · run_91"
        tool="pay.invoice"
        actionClass="financial"
        target="Vendor A"
        amount="₩420,000"
        payloadSha256="90fe12a8c013"
        policyEpoch={7}
        onDecide={onDecide}
      />,
    );
    expect(screen.getByText("생체 인증 필수 — financial / destructive")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /항상 허용/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /이 세션 동안 허용/ })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /생체 인증으로 승인/ }));
    expect(onDecide).toHaveBeenCalledWith("once");
  });
});

describe("FSM, Halt, Empty, and Ambient primitives", () => {
  it("exports complete FSM state inventories and deliverable flow", () => {
    expect(Object.keys(BOT_RUN_STATES)).toHaveLength(14);
    expect(Object.keys(BOT_COMPUTER_STATES)).toHaveLength(6);
    expect(Object.keys(ROOM_STATES)).toHaveLength(7);
    expect(Object.keys(ACTION_CLASS_SPEC)).toHaveLength(12);
    expect(ANTI_LOOP_CONDITIONS.map((condition) => condition.id)).toEqual([
      "max_hops",
      "duplicate_edge",
      "bot_visits",
      "no_progress",
    ]);

    const { container } = render(
      <div>
        <ProvenancePill>저장소 계약 · 규범</ProvenancePill>
        <DeliverableFlow current="SEALED" signoffRequired />
        <ActionClassBadge actionClass="financial" />
      </div>,
    );
    expect(screen.getByText("SIGNED_OFF")).toBeTruthy();
    expect(
      container.querySelector('[data-action-class="financial"]')?.getAttribute("data-side-effect"),
    ).toBe("1");
  });

  it("enforces two-step release on GlobalHaltControl and renders hold + containment grade", () => {
    const onTrigger = vi.fn();
    const onRelease = vi.fn();
    const { rerender } = render(
      <GlobalHaltControl active={false} onTrigger={onTrigger} onRelease={onRelease} />,
    );
    fireEvent.click(screen.getByRole("button", { name: /전체 봇 멈춤/ }));
    expect(onTrigger).toHaveBeenCalledTimes(1);

    rerender(<GlobalHaltControl active onTrigger={onTrigger} onRelease={onRelease} />);
    const step2 = screen.getByRole("button", {
      name: /2단계 — 전체 봇 다시 켜기/,
    }) as HTMLButtonElement;
    expect(step2.disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: /1단계 — 멈춤 해제 의사 확인/ }));
    expect(step2.disabled).toBe(false);
    fireEvent.click(step2);
    expect(onRelease).toHaveBeenCalledTimes(1);

    render(
      <>
        <HoldControls repoName="agentflow" generation={3} />
        <ContainmentGradeBanner grade="D" containment="seatbelt" />
      </>,
    );
    expect(screen.getByText("자동 작업 잠김 · agentflow")).toBeTruthy();
    expect(screen.getByText("범위 등급 D · containment: seatbelt")).toBeTruthy();
  });

  it("caps EmptyView starter suggestions at 4 and renders ambient + surface helpers", () => {
    const onSelect = vi.fn();
    render(
      <div>
        <EmptyView
          brandWatermark
          title="기다리는 결정이 없습니다"
          suggestions={[
            { icon: "board", prompt: "Q1", onSelect },
            { icon: "check", prompt: "Q2", onSelect },
            { icon: "shield", prompt: "Q3", onSelect },
            { icon: "pr", prompt: "Q4", onSelect },
            { icon: "info", prompt: "Q5", onSelect },
          ]}
        />
        <RowSkeleton count={2} />
        <Card>
          <StatCard label="Runs" value={12} detail="+3 today" />
          <Meter value={60} max={100} tone="done" />
          <KeyValueList items={[{ label: "epoch", value: "7" }]} />
        </Card>
        <SubagentChipBar
          parentName="Chief of Staff"
          activeId={null}
          childrenItems={[{ id: "c1", name: "Finance Recon", state: "WORKING" }]}
        />
        <ShortcutList items={[{ keys: "⌘K", label: "커맨드 팔레트" }]} />
        <AmbientToastCard title="Finance Recon · 승인 필요" detail="대화 열기" />
        <DsIcon name="board" size={20} />
      </div>,
    );
    expect(screen.getByText("Q4")).toBeTruthy();
    expect(screen.queryByText("Q5")).toBeNull();
    expect(screen.getByText("커맨드 팔레트")).toBeTruthy();
    expect(screen.getByText("Finance Recon · 승인 필요")).toBeTruthy();
  });
});
