import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  NaraAlert,
  NaraAsk,
  NaraCal,
  NaraDock,
  NaraFlow,
  NaraForm,
  NaraHead,
  NaraHist,
  NaraInput,
  NaraMsg,
  NaraNote,
  NaraNum,
  NaraOut,
  NaraOverlayScreen,
  NaraOverviewCard,
  NaraPick,
  NaraPip,
  NaraPipStrip,
  NaraProviderMark,
  NaraRightStack,
  NaraRow,
  NaraRun,
  NaraSent,
  NaraSheet,
  NaraSheetGuardProvider,
  NaraShell,
  NaraSift,
  NaraStop,
  NaraView,
} from "@/components/nara";

afterEach(cleanup);

describe("nara common components", () => {
  it("renders shell and caps head inline actions at 3 with overflow menu", () => {
    const onSelect = vi.fn();
    render(
      <NaraShell
        header={
          <NaraHead
            title="제목"
            actions={[
              { id: "a1", label: "동작 1", onSelect },
              { id: "a2", label: "동작 2", onSelect },
              { id: "a3", label: "동작 3", onSelect },
              { id: "a4", label: "동작 4", onSelect },
            ]}
          />
        }
        main={<p>본문</p>}
      />,
    );
    expect(document.querySelectorAll("[data-head-action]")).toHaveLength(3);
    expect(screen.getByTestId("nara-head-overflow")).toBeTruthy();
  });

  it("manages overview expand/collapse, pip collapse, and narrow strip", () => {
    const toggleCollapse = vi.fn();
    const { rerender } = render(
      <NaraRightStack>
        <NaraOverviewCard
          sections={[
            {
              id: "changes",
              title: "바뀐 파일",
              initialCount: 2,
              items: [
                { id: "1", label: "a.ts" },
                { id: "2", label: "b.ts" },
                { id: "3", label: "c.ts" },
              ],
            },
          ]}
        />
        <NaraPip
          item={{ id: "p1", sessionId: "s1", name: "Pixel 10", kind: "emulator" }}
          collapsed={false}
          onToggleCollapse={toggleCollapse}
        />
      </NaraRightStack>,
    );
    expect(screen.queryByText("c.ts")).toBeNull();
    fireEvent.click(screen.getByTestId("nara-overview-toggle-changes"));
    expect(screen.getByText("c.ts")).toBeTruthy();
    expect(screen.getByTestId("nara-pip-body")).toBeTruthy();

    rerender(
      <NaraRightStack>
        <NaraOverviewCard sections={[]} />
        <NaraPip
          item={{ id: "p1", sessionId: "s1", name: "Pixel 10", kind: "emulator" }}
          collapsed
          onToggleCollapse={toggleCollapse}
        />
      </NaraRightStack>,
    );
    expect(screen.queryByTestId("nara-overview-card")).toBeNull();
    expect(screen.queryByTestId("nara-pip-body")).toBeNull();
    expect(screen.getByTestId("nara-pip").getAttribute("data-pip-collapsed")).toBe("true");

    render(
      <NaraPipStrip
        item={{ id: "p1", sessionId: "s1", name: "Pixel 10", kind: "emulator" }}
        onOpen={vi.fn()}
      />,
    );
    expect(screen.getByTestId("nara-pip-strip").textContent).toContain("Pixel 10");
  });

  it("renders single-replacement dock wide state and width toggle", () => {
    const onToggleWide = vi.fn();
    render(
      <NaraDock title="보기" wide onToggleWide={onToggleWide} onClose={vi.fn()}>
        <p>내용</p>
      </NaraDock>,
    );
    const dock = document.querySelector('[data-part="dock"]');
    expect(dock?.getAttribute("data-wide")).toBe("true");
    fireEvent.click(screen.getByTestId("nara-dock-width-toggle"));
    expect(onToggleWide).toHaveBeenCalledTimes(1);
  });

  it("caps alert buttons at 2 and blocks nested sheets", () => {
    render(
      <NaraSheetGuardProvider>
        <NaraSheet open title="바깥 시트" onClose={vi.fn()}>
          <p>첫 번째</p>
        </NaraSheet>
        <NaraOverlayScreen open title="겹치는 시트" onClose={vi.fn()}>
          <p>두 번째</p>
        </NaraOverlayScreen>
      </NaraSheetGuardProvider>,
    );
    expect(screen.getByText("바깥 시트")).toBeTruthy();
    expect(screen.queryByText("겹치는 시트")).toBeNull();

    cleanup();
    render(
      <NaraAlert
        open
        title="확인"
        onClose={vi.fn()}
        actions={[
          { label: "취소", onSelect: vi.fn() },
          { label: "계속", primary: true, onSelect: vi.fn() },
          { label: "무시됨", onSelect: vi.fn() },
        ]}
      />,
    );
    expect(screen.getByRole("alertdialog").getAttribute("data-action-count")).toBe("2");
    expect(screen.queryByText("무시됨")).toBeNull();
  });

  it("handles msg fallback mark, input suggestion Tab insert only, and offline lock", () => {
    const onChange = vi.fn();
    const onSend = vi.fn();
    render(
      <>
        <NaraProviderMark name="unknown-engine" />
        <NaraMsg sender="user" author="나" content="안녕" />
        <NaraMsg sender="assistant" author="unknown-engine" content="답변" evidence="guess" />
        <NaraInput
          value=""
          onChange={onChange}
          onSend={onSend}
          suggestion="테스트를 돌려 줘"
          suggestionIndex={0}
          suggestionTotal={2}
        />
      </>,
    );
    expect(screen.getAllByTestId("nara-provider-mark")[0]?.textContent).toBe("U");
    expect(screen.getByTestId("nara-msg-user-box")).toBeTruthy();
    expect(screen.getByTestId("nara-msg-evidence-guess")).toBeTruthy();
    const box = screen.getByRole("textbox", { name: "메시지" });
    fireEvent.keyDown(box, { key: "Tab" });
    expect(onChange).toHaveBeenCalledWith("테스트를 돌려 줘");
    expect(onSend).not.toHaveBeenCalled();

    fireEvent.keyDown(box, { key: "Enter" });
    expect(onSend).not.toHaveBeenCalled();
  });

  it("enforces ask, run, flow, out, note, row, view contracts", () => {
    const onCheckFirst = vi.fn();
    render(
      <>
        <NaraAsk
          question="보낼까요?"
          unknownOutcome
          onCheckFirst={onCheckFirst}
          onPrimary={vi.fn()}
          pageIndex={0}
          pageTotal={3}
        />
        <NaraRun
          sentence="조사 중"
          timeLabel="1분"
          doneCount={2}
          totalCount={4}
          failedCount={1}
          unknownCount={2}
          watchCheckedCount={0}
          watchPeriod="24시간"
          lastGoodTime="09:00"
        />
        <NaraFlow steps={[{ id: "1", label: "혼자", owner: "AI", state: "now" }]} />
        <NaraOut items={[]} />
        <NaraNote title="연결 실패" reason="응답 없음" tone="failed" count={3} />
        <NaraRow title="확인 대기" state="unknown" selectable checked={false} />
        <NaraView title="파일" kind="code" state="ready" onQuote={vi.fn()}>
          <pre>code</pre>
        </NaraView>
      </>,
    );
    expect(screen.getByTestId("nara-ask-pager").textContent).toBe("1/3");
    fireEvent.click(screen.getByTestId("nara-ask-check-first"));
    expect(onCheckFirst).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId("nara-run-failed-count").textContent).toContain("1");
    expect(screen.getByTestId("nara-run-unknown-count").textContent).toContain("2");
    expect(document.querySelector('[data-part="flow"]')).toBeNull();
    expect(document.querySelector('[data-part="out"]')).toBeNull();
    expect(screen.getByTestId("nara-note-count").textContent).toBe("3건");
    expect(screen.getByTestId("nara-row-unknown")).toBeTruthy();
    expect((screen.getByRole("checkbox", { name: "확인 대기" }) as HTMLInputElement).disabled).toBe(
      true,
    );
    expect(screen.getByTestId("nara-view-quote")).toBeTruthy();
  });

  it("enforces sift, sent, hist, num, cal, pick, form, stop contracts", () => {
    const onStop = vi.fn();
    render(
      <>
        <NaraSift
          items={[{ id: "1", title: "항목", aiGuess: "고르기" }]}
          activeIndex={0}
          onActiveIndexChange={vi.fn()}
          onDecide={vi.fn()}
        />
        <NaraSent
          items={[
            {
              id: "m1",
              recipient: "민수",
              subject: "안내",
              status: "unknown",
              timeLabel: "10:00",
              onResend: vi.fn(),
            },
          ]}
        />
        <NaraHist
          entries={[
            {
              id: "h1",
              timeLabel: "10:00",
              change: "설정 바꿈",
              actor: "나",
              cannotRevertReason: "외부 전송 완료",
            },
          ]}
        />
        <NaraNum label="사용량" value={0} state="failed" />
        <NaraCal days={[{ key: "1", label: "1", tone: "today" }]} items={[]} />
        <NaraPick
          options={[
            { id: "d1", label: "작업 폴더", storageInfo: "남음 12GB" },
            { id: "d2", label: "문서" },
          ]}
          onSelect={vi.fn()}
        />
        <NaraForm
          fields={[{ id: "f1", label: "이름", control: <span>값</span> }]}
          automationSummary="매일 오전 9시에 요약해요."
          offline
          onSave={vi.fn()}
        />
        <NaraStop scope="all" targetLabel="전부" state="idle" onStop={onStop} />
      </>,
    );
    expect(screen.getByTestId("nara-sift-remaining").textContent).toContain("1 / 1");
    expect(screen.getByTestId("nara-sift-ai-guess")).toBeTruthy();
    expect(screen.queryByTestId("nara-sent-resend-m1")).toBeNull();
    expect(screen.getByTestId("nara-hist-locked-h1")).toBeTruthy();
    expect(screen.getByTestId("nara-num-failed")).toBeTruthy();
    expect(screen.getByText("예약이 없어요.")).toBeTruthy();
    expect(screen.getByText("남음 12GB")).toBeTruthy();
    expect(screen.getByTestId("nara-form-automation-summary")).toBeTruthy();
    expect((screen.getByTestId("nara-form-save") as HTMLButtonElement).disabled).toBe(true);

    fireEvent.click(screen.getByTestId("nara-stop-btn-all"));
    expect(onStop).not.toHaveBeenCalled();
    expect(screen.getByRole("alertdialog")).toBeTruthy();
  });
});
