import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  NaraAlert,
  NaraAsk,
  NaraHead,
  NaraInput,
  NaraMsg,
  NaraNum,
  NaraOverlayScreen,
  NaraOverviewCard,
  NaraPip,
  NaraPipStrip,
  NaraProviderMark,
  NaraRow,
  NaraRun,
  NaraSent,
  NaraSheet,
  NaraSheetGuardProvider,
  NaraSift,
  NaraStop,
} from "@/components/nara";
import { isExecutableFile } from "@/lib/executable-file";
import { MESSAGES } from "@/lib/i18n";
import { useLocaleStore } from "@/stores/locale";

afterEach(cleanup);

describe("nara common components", () => {
  it("caps head inline actions at 3 with overflow menu", () => {
    const onSelect = vi.fn();
    render(
      <NaraHead
        title="제목"
        actions={[
          { id: "a1", label: "동작 1", onSelect },
          { id: "a2", label: "동작 2", onSelect },
          { id: "a3", label: "동작 3", onSelect },
          { id: "a4", label: "동작 4", onSelect },
        ]}
      />,
    );
    expect(document.querySelectorAll("[data-head-action]")).toHaveLength(3);
    expect(screen.getByTestId("nara-head-overflow")).toBeTruthy();
  });

  it("blocks nested sheets, allows alert over sheet, keeps focus across inline rerenders, and pops only top dialog on Escape", () => {
    const onCloseSheet = vi.fn();
    const onCloseAlert = vi.fn();
    const opener = document.createElement("button");
    opener.textContent = "열기";
    document.body.appendChild(opener);
    opener.focus();

    const { rerender } = render(
      <NaraSheetGuardProvider>
        <NaraSheet open title="바깥 시트" onClose={() => onCloseSheet()}>
          <input aria-label="시트 입력칸" type="text" />
        </NaraSheet>
        <NaraOverlayScreen open title="겹치는 시트" onClose={vi.fn()}>
          <p>두 번째</p>
        </NaraOverlayScreen>
        <NaraAlert
          open
          allowOverSheet
          title="확인"
          onClose={() => onCloseAlert()}
          actions={[
            { label: "취소", onSelect: vi.fn() },
            { label: "계속", primary: true, onSelect: vi.fn() },
            { label: "무시됨", onSelect: vi.fn() },
          ]}
        />
      </NaraSheetGuardProvider>,
    );
    expect(screen.getByText("바깥 시트")).toBeTruthy();
    expect(screen.queryByText("겹치는 시트")).toBeNull();
    const alert = screen.getByRole("alertdialog");
    expect(alert.getAttribute("data-action-count")).toBe("2");
    expect(screen.queryByText("무시됨")).toBeNull();
    expect(alert.contains(document.activeElement)).toBe(true);

    fireEvent.keyDown(window, { key: "Escape" });
    expect(onCloseAlert).toHaveBeenCalledTimes(1);
    expect(onCloseSheet).not.toHaveBeenCalled();

    rerender(
      <NaraSheetGuardProvider>
        <NaraSheet open title="바깥 시트" onClose={() => onCloseSheet()}>
          <input aria-label="시트 입력칸" type="text" />
        </NaraSheet>
      </NaraSheetGuardProvider>,
    );
    const input = screen.getByRole("textbox", { name: "시트 입력칸" });
    input.focus();
    expect(document.activeElement).toBe(input);

    rerender(
      <NaraSheetGuardProvider>
        <NaraSheet open title="바깥 시트" onClose={() => onCloseSheet()}>
          <input aria-label="시트 입력칸" type="text" />
        </NaraSheet>
      </NaraSheetGuardProvider>,
    );
    expect(document.activeElement).toBe(input);

    fireEvent.keyDown(window, { key: "Escape" });
    expect(onCloseSheet).toHaveBeenCalledTimes(1);

    rerender(
      <NaraSheetGuardProvider>
        <NaraSheet open={false} title="바깥 시트" onClose={vi.fn()}>
          <p>첫 번째</p>
        </NaraSheet>
      </NaraSheetGuardProvider>,
    );
    expect(document.activeElement).toBe(opener);

    rerender(
      <NaraSheetGuardProvider>
        <NaraSheet open={false} title="바깥 시트" onClose={vi.fn()}>
          <p>첫 번째</p>
        </NaraSheet>
        <NaraOverlayScreen open title="두 번째 시트" onClose={vi.fn()}>
          <p>다시 열림</p>
        </NaraOverlayScreen>
      </NaraSheetGuardProvider>,
    );
    expect(screen.getByText("두 번째 시트")).toBeTruthy();
    opener.remove();
  });

  it("keeps keyboard selection independent of row navigation and locks unknown rows", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();
    const onToggleCheck = vi.fn();
    const { rerender } = render(
      <NaraRow
        title="항목"
        selectable
        checked={false}
        onSelect={onSelect}
        onToggleCheck={onToggleCheck}
      />,
    );
    const checkbox = screen.getByRole("checkbox", { name: "항목" });
    const rowButton = screen.getByRole("button", { name: "항목" });
    expect(rowButton.contains(checkbox)).toBe(false);

    await user.tab();
    expect(document.activeElement).toBe(checkbox);
    await user.keyboard(" ");
    expect(onToggleCheck).toHaveBeenCalledWith(true);
    expect(onSelect).not.toHaveBeenCalled();

    fireEvent.click(rowButton);
    expect(onSelect).toHaveBeenCalledTimes(1);
    rerender(
      <NaraRow title="항목" selectable checked state="unknown" onToggleCheck={onToggleCheck} />,
    );
    const locked = screen.getByRole<HTMLInputElement>("checkbox", { name: "항목", checked: true });
    expect(locked.disabled).toBe(true);
    await user.click(locked);
    expect(onToggleCheck).toHaveBeenCalledTimes(1);
  });

  it("handles unknown outcome, offline locks, busy Enter send, and watch expandable", () => {
    const onChange = vi.fn();
    const onSend = vi.fn();
    const onCheckFirst = vi.fn();
    const onStop = vi.fn();
    render(
      <>
        <NaraProviderMark name="unknown-engine" />
        <NaraMsg sender="user" author="나" content="안녕" />
        <NaraInput value="추가 질문" busy onChange={onChange} onSend={onSend} />
        <NaraAsk
          question="보낼까요?"
          unknownOutcome
          onCheckFirst={onCheckFirst}
          onPrimary={vi.fn()}
          pageIndex={0}
          pageTotal={3}
        />
        <NaraRun sentence="0건 감시" timeLabel="1분" watchCheckedCount={0} watchPeriod="24시간" />
        <NaraSent
          offline
          items={[
            {
              id: "m1",
              recipient: "민수",
              subject: "안내",
              status: "unknown",
              timeLabel: "10:00",
              onResend: vi.fn(),
            },
            {
              id: "m2",
              recipient: "영희",
              subject: "공지",
              status: "sent",
              timeLabel: "10:01",
              onRecall: vi.fn(),
            },
          ]}
        />
        <NaraNum label="사용량" value={0} state="failed" />
        <NaraStop scope="all" targetLabel="전부" state="idle" onStop={onStop} />
      </>,
    );

    expect(screen.getByTestId("nara-provider-mark").textContent).toBe("U");
    fireEvent.keyDown(screen.getByRole("textbox", { name: "메시지" }), { key: "Enter" });
    expect(onSend).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByTestId("nara-ask-check-first"));
    expect(onCheckFirst).toHaveBeenCalledTimes(1);

    const runBtn = screen.getByRole("button", { name: /0건 감시/ });
    expect(runBtn.hasAttribute("disabled")).toBe(false);
    fireEvent.click(runBtn);
    expect(screen.getByText(/확인한 건수 0/)).toBeTruthy();

    expect(screen.queryByTestId("nara-sent-resend-m1")).toBeNull();
    expect((screen.getByTestId("nara-sent-recall-m2") as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByTestId("nara-num-failed")).toBeTruthy();

    fireEvent.click(screen.getByTestId("nara-stop-btn-all"));
    expect(onStop).not.toHaveBeenCalled();
    expect(screen.getByRole("alertdialog")).toBeTruthy();
  });

  it("avoids duplicate PiP label and expands overview sections", () => {
    render(
      <>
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
          item={{ id: "p1", sessionId: "s1", name: "브라우저", kind: "browser" }}
          collapsed={false}
          onToggleCollapse={vi.fn()}
        />
        <NaraPipStrip
          item={{ id: "p1", sessionId: "s1", name: "브라우저", kind: "browser" }}
          onOpen={vi.fn()}
        />
      </>,
    );
    expect(screen.queryByText("c.ts")).toBeNull();
    fireEvent.click(screen.getByTestId("nara-overview-toggle-changes"));
    expect(screen.getByText("c.ts")).toBeTruthy();
    expect(screen.getByTestId("nara-pip-strip").textContent).not.toContain("브라우저 · 브라우저");
  });

  it("checks server isExecutable priority, extended extensions, and app bundle inner paths", () => {
    expect(isExecutableFile("notes.txt", true)).toBe(true);
    expect(isExecutableFile("run.sh", false)).toBe(false);
    expect(isExecutableFile("deploy.sh")).toBe(true);
    expect(isExecutableFile("Tool.app/")).toBe(true);
    expect(isExecutableFile("Tool.app/Contents/MacOS/tool")).toBe(true);
    expect(isExecutableFile("launch.command")).toBe(true);
    expect(isExecutableFile("setup.ps1")).toBe(true);
    expect(isExecutableFile("install.mpkg")).toBe(true);
    expect(isExecutableFile("app.jar")).toBe(true);
    expect(isExecutableFile("pkg.deb")).toBe(true);
    expect(isExecutableFile("pkg.rpm")).toBe(true);
    expect(isExecutableFile("script.scpt")).toBe(true);
    expect(isExecutableFile("run.action")).toBe(true);
    expect(isExecutableFile("flow.workflow")).toBe(true);
    expect(isExecutableFile("open.terminal")).toBe(true);
    expect(isExecutableFile("legacy.com")).toBe(true);
    expect(isExecutableFile("README.md")).toBe(false);
  });

  it("guards NaraSheet Escape during CJK IME composition and keeps ko/en i18n parity for NaraSift", () => {
    const onClose = vi.fn();
    render(
      <NaraSheetGuardProvider>
        <NaraSheet open title="입력 시트" onClose={onClose}>
          <input aria-label="한글 입력" type="text" />
        </NaraSheet>
      </NaraSheetGuardProvider>,
    );
    fireEvent.keyDown(window, { key: "Escape", isComposing: true });
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.keyDown(window, { key: "Escape", keyCode: 229 });
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);

    expect(Object.keys(MESSAGES.en).length).toBe(Object.keys(MESSAGES.ko).length);

    useLocaleStore.getState().setLanguage("en");
    const enView = render(
      <NaraSift
        items={[{ id: "1", title: "Card 1", aiGuess: "keep" }]}
        activeIndex={0}
        onActiveIndexChange={vi.fn()}
        onDecide={vi.fn()}
      />,
    );
    expect(screen.getByTestId("nara-sift-remaining").textContent).toBe("Remaining 1 / 1");
    expect(screen.getByRole("button", { name: "Pick" })).toBeTruthy();
    enView.unmount();

    useLocaleStore.getState().setLanguage("ko");
    render(
      <NaraSift
        items={[{ id: "1", title: "카드 1", aiGuess: "유지" }]}
        activeIndex={0}
        onActiveIndexChange={vi.fn()}
        onDecide={vi.fn()}
      />,
    );
    expect(screen.getByTestId("nara-sift-remaining").textContent).toBe("남은 수 1 / 1");
    expect(screen.getByRole("button", { name: "고르기" })).toBeTruthy();
  });
});
