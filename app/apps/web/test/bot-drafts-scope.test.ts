import { afterEach, describe, expect, it } from "vitest";
import { useBotDraftStore } from "@/stores/bot-drafts";
import { useConnectionStore } from "@/stores/connection";

function file(name: string) {
  return { type: "file" as const, id: name, path: name, name, data: "YWJj" };
}

function resetStores() {
  useConnectionStore.setState({
    auth: "ok",
    hostInstanceId: "host-a",
    accountScope: "acct-a",
  });
  useBotDraftStore.getState().purgeAll();
  localStorage.clear();
  sessionStorage.clear();
}

describe("Option A handle-owned auth-scoped 1:1 bot draft store", () => {
  afterEach(() => {
    resetStores();
  });

  it("isolates drafts by handle (host, account, target) with zero web storage persistence and editGen enforcement", () => {
    resetStores();
    const hA1 = useBotDraftStore.getState().issueHandle("bot-a");
    const hB = useBotDraftStore.getState().issueHandle("bot-b");
    expect(hA1).not.toBeNull();
    expect(hB).not.toBeNull();

    useBotDraftStore.getState().writeDraft(hA1, "민감한 1:1 초안", 5, [file("spec.md")]);
    useBotDraftStore.getState().writeFocus(hA1, true);

    expect(useBotDraftStore.getState().readDraft(hA1)).toMatchObject({
      text: "민감한 1:1 초안",
      caret: 5,
      wasFocused: true,
      attachments: [file("spec.md")],
    });
    expect(useBotDraftStore.getState().readDraft(hB)).toBeUndefined();

    const hA2 = useBotDraftStore.getState().issueHandle("bot-a");
    expect(useBotDraftStore.getState().writeDraft(hA1, "오래된 핸들 덮어쓰기")).toBe(0);
    expect(useBotDraftStore.getState().endComposition(hA1, "오래된 IME", 5)).toBe(false);
    expect(useBotDraftStore.getState().readDraft(hA2)?.text).toBe("민감한 1:1 초안");

    expect(localStorage.length).toBe(0);
    expect(sessionStorage.length).toBe(0);
  });

  it("preserves cold-boot null->hostInstanceId and null->accountScope re-key within the same authEpoch", () => {
    useConnectionStore.setState({
      auth: "ok",
      hostInstanceId: null,
      accountScope: null,
    });
    useBotDraftStore.getState().purgeAll();
    const epochBefore = useBotDraftStore.getState().authEpoch;

    const bootHandle = useBotDraftStore.getState().issueHandle("bot-a");
    useBotDraftStore.getState().writeDraft(bootHandle, "부팅 직후 초안", 4);
    useBotDraftStore.getState().writeFocus(bootHandle, true);
    useBotDraftStore.getState().beginComposition(bootHandle, "부팅 직후 초안조합", 9);

    useConnectionStore.getState().setHostMode("normal", "host-1");
    useConnectionStore.getState().setAccountScope("acct-1");

    expect(useBotDraftStore.getState().authEpoch).toBe(epochBefore);
    expect(useBotDraftStore.getState().hasPendingComposition()).toBe(true);
    expect(useBotDraftStore.getState().readDraft(bootHandle)?.text).toBe("부팅 직후 초안");
    expect(useBotDraftStore.getState().flushComposition(bootHandle)).toBe(true);
    expect(useBotDraftStore.getState().readDraft(bootHandle)?.text).toBe("부팅 직후 초안조합");
    useBotDraftStore.getState().writeFocus(bootHandle, false);
    expect(useBotDraftStore.getState().readDraft(bootHandle)?.wasFocused).toBe(false);
  });

  it("re-keys an empty-entries handle across a simultaneous hostInstanceId and accountScope null->non-null setState", () => {
    useConnectionStore.setState({
      auth: "ok",
      hostInstanceId: null,
      accountScope: null,
    });
    useBotDraftStore.getState().purgeAll();
    const epochBefore = useBotDraftStore.getState().authEpoch;

    const bootHandle = useBotDraftStore.getState().issueHandle("bot-a");
    expect(bootHandle).not.toBeNull();
    expect(Object.keys(useBotDraftStore.getState().entries)).toHaveLength(0);

    useConnectionStore.setState({
      hostInstanceId: "host-sim-1",
      accountScope: "acct-sim-1",
    });

    expect(useBotDraftStore.getState().authEpoch).toBe(epochBefore);
    const resolvedKey = useBotDraftStore.getState().resolveHandleKey(bootHandle);
    expect(resolvedKey).not.toBeNull();
    expect(resolvedKey).not.toBe(bootHandle?.scopeKey);
    expect(JSON.parse(resolvedKey ?? "[]")).toEqual([
      expect.stringMatching(/\|host-sim-1$/),
      "acct-sim-1",
      "bot:bot-a",
    ]);

    expect(useBotDraftStore.getState().writeDraft(bootHandle, "동시 리키 후 첫 입력", 6)).toBe(1);
    const freshHandle = useBotDraftStore.getState().issueHandle("bot-a");
    expect(useBotDraftStore.getState().readDraft(freshHandle)).toMatchObject({
      text: "동시 리키 후 첫 입력",
      caret: 6,
    });
  });

  it("atomically purges drafts, IME buffer, focus, and handle authority on account switch, host switch, logout, and same-account re-login", () => {
    const scenarios = [
      {
        name: "account-switch",
        trigger: () => useConnectionStore.getState().setAccountScope("acct-b"),
      },
      {
        name: "host-switch",
        trigger: () => useConnectionStore.getState().setHostMode("normal", "host-b"),
      },
      {
        name: "logout",
        trigger: () => useConnectionStore.getState().setAuth("unauthorized"),
      },
      {
        name: "same-account-relogin",
        trigger: () => {
          useConnectionStore.getState().setAuth("unauthorized");
          useConnectionStore.setState({
            auth: "ok",
            hostInstanceId: "host-a",
            accountScope: "acct-a",
          });
        },
      },
    ];

    for (const scenario of scenarios) {
      resetStores();
      const oldHandle = useBotDraftStore.getState().issueHandle("bot-a");
      useBotDraftStore.getState().writeDraft(oldHandle, `${scenario.name} 초안`);
      useBotDraftStore.getState().writeAttachments(oldHandle, [file("scope.txt")]);
      useBotDraftStore.getState().writeFocus(oldHandle, true);
      useBotDraftStore.getState().beginComposition(oldHandle, `${scenario.name} 조합중`, 10);
      expect(useBotDraftStore.getState().hasPendingComposition()).toBe(true);

      scenario.trigger();

      expect(Object.keys(useBotDraftStore.getState().entries)).toHaveLength(0);
      expect(useBotDraftStore.getState().hasPendingComposition()).toBe(false);

      expect(useBotDraftStore.getState().flushComposition(oldHandle)).toBe(false);
      expect(useBotDraftStore.getState().endComposition(oldHandle, "늦은 조합", 5)).toBe(false);
      expect(useBotDraftStore.getState().writeDraft(oldHandle, "후속 입력")).toBe(0);
      useBotDraftStore.getState().writeAttachments(oldHandle, [file("late.txt")]);
      useBotDraftStore.getState().writeCaret(oldHandle, 2);
      useBotDraftStore.getState().writeFocus(oldHandle, false);
      expect(useBotDraftStore.getState().clearDraftWithHandle(oldHandle)).toBe(0);
      expect(useBotDraftStore.getState().prefillIfEmpty(oldHandle, "bot-a", "프리필").applied).toBe(
        false,
      );
      expect(Object.keys(useBotDraftStore.getState().entries)).toHaveLength(0);
    }
  });

  it("isolates stale submit failures by handle authEpoch and generation", () => {
    resetStores();
    const h1 = useBotDraftStore.getState().issueHandle("bot-a");
    useBotDraftStore.getState().writeDraft(h1, "첫 요청 초안", 6, [file("report.pdf")]);
    const token1 = useBotDraftStore.getState().beginSubmit(h1);
    expect(useBotDraftStore.getState().readDraft(h1)?.text).toBe("");

    const h1Detail = useBotDraftStore.getState().issueHandle("bot-a");
    expect(useBotDraftStore.getState().restoreFailedSubmit(token1)).toBe(true);
    expect(useBotDraftStore.getState().readDraft(h1Detail)).toMatchObject({
      text: "첫 요청 초안",
      caret: 6,
      attachments: [file("report.pdf")],
    });

    const token2 = useBotDraftStore.getState().beginSubmit(h1Detail);
    useBotDraftStore.getState().writeDraft(h1Detail, "다음 글 작성 중");
    expect(useBotDraftStore.getState().restoreFailedSubmit(token2)).toBe(false);
    expect(useBotDraftStore.getState().readDraft(h1Detail)?.text).toBe("다음 글 작성 중");

    useBotDraftStore.getState().clearDraftWithHandle(h1Detail);
    expect(useBotDraftStore.getState().restoreFailedSubmit(token2)).toBe(false);

    useBotDraftStore.getState().writeDraft(h1Detail, "계정 전환 전 요청");
    const token3 = useBotDraftStore.getState().beginSubmit(h1Detail);
    useConnectionStore.getState().setAccountScope("acct-b");
    expect(useBotDraftStore.getState().restoreFailedSubmit(token3)).toBe(false);
    expect(Object.keys(useBotDraftStore.getState().entries)).toHaveLength(0);
  });

  it("protects whitespace-only and attachment-only drafts in prefillIfEmpty while filling completely empty drafts", () => {
    resetStores();
    const caller = useBotDraftStore.getState().issueHandle("bot-caller");

    const wsTarget = useBotDraftStore.getState().issueHandle("bot-whitespace");
    useBotDraftStore.getState().writeDraft(wsTarget, "  \n  ", 5, []);
    const wsRes = useBotDraftStore.getState().prefillIfEmpty(caller, "bot-whitespace", "추천 문구");
    expect(wsRes).toEqual({ applied: false, existingNonEmpty: true });
    expect(useBotDraftStore.getState().readDraft(wsTarget)).toMatchObject({
      text: "  \n  ",
      attachments: [],
    });

    const attTarget = useBotDraftStore.getState().issueHandle("bot-attachment");
    useBotDraftStore.getState().writeDraft(attTarget, "", 0, [file("brief.pdf")]);
    const attRes = useBotDraftStore
      .getState()
      .prefillIfEmpty(caller, "bot-attachment", "추천 문구");
    expect(attRes).toEqual({ applied: false, existingNonEmpty: true });
    expect(useBotDraftStore.getState().readDraft(attTarget)).toMatchObject({
      text: "",
      attachments: [file("brief.pdf")],
    });

    const emptyTarget = useBotDraftStore.getState().issueHandle("bot-empty");
    const emptyRes = useBotDraftStore.getState().prefillIfEmpty(caller, "bot-empty", "추천 문구");
    expect(emptyRes).toEqual({ applied: true, existingNonEmpty: false });
    expect(useBotDraftStore.getState().readDraft(emptyTarget)).toMatchObject({
      text: "추천 문구",
      caret: 5,
      attachments: [],
    });
  });
});
