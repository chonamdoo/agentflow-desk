import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import {
  AuthoritySummary,
  BotProse,
  ContainmentGradeBanner,
  DsApprovalCard,
  GENUI_FORBIDDEN_KINDS,
  GenUiSurface,
  GlobalHaltControl,
  HoldControls,
  ReadOnlyDelegationLink,
} from "@/components/ui/design-system";

describe("GenUiFrame and GenUiSurface", () => {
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
});
