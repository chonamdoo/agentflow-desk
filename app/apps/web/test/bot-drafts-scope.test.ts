import { afterEach, describe, expect, it } from "vitest";
import { resolveBotDraftHost, resolveBotDraftScope, useBotDraftStore } from "@/stores/bot-drafts";
import { useConnectionStore } from "@/stores/connection";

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

describe("auth-scoped 1:1 bot memory draft store", () => {
  afterEach(() => {
    resetStores();
  });

  it("isolates drafts strictly by (host, account, target) without persisting to web storage", () => {
    resetStores();
    const botA = resolveBotDraftScope("bot-a");
    const botB = resolveBotDraftScope("bot-b");
    const otherHost = resolveBotDraftScope("bot-a", { host: resolveBotDraftHost("host-b") });
    const otherAccount = resolveBotDraftScope("bot-a", { account: "acct-b" });

    useBotDraftStore.getState().setDraft(botA, "민감한 1:1 초안", 5, ["spec.md"]);
    useBotDraftStore.getState().setDraftFocus(botA, true);

    expect(useBotDraftStore.getState().getDraft(botA)).toMatchObject({
      text: "민감한 1:1 초안",
      caret: 5,
      wasFocused: true,
      attachments: ["spec.md"],
    });
    expect(useBotDraftStore.getState().getDraft(botB)).toBeUndefined();
    expect(useBotDraftStore.getState().getDraft(otherHost)).toBeUndefined();
    expect(useBotDraftStore.getState().getDraft(otherAccount)).toBeUndefined();

    expect(localStorage.length).toBe(0);
    expect(sessionStorage.length).toBe(0);
  });

  it("purges all drafts immediately on logout, account switch, or host switch while preserving cold-boot discovery", () => {
    useConnectionStore.setState({
      auth: "ok",
      hostInstanceId: null,
      accountScope: null,
    });
    useBotDraftStore.getState().purgeAll();

    const bootScope = resolveBotDraftScope("bot-a");
    useBotDraftStore.getState().setDraft(bootScope, "부팅 직후 초안", 4);

    useConnectionStore.getState().setHostMode("normal", "host-1");
    useConnectionStore.getState().setAccountScope("acct-1");
    expect(useBotDraftStore.getState().getDraft(resolveBotDraftScope("bot-a"))?.text).toBe(
      "부팅 직후 초안",
    );

    useConnectionStore.getState().setAccountScope("acct-2");
    expect(Object.keys(useBotDraftStore.getState().entries)).toHaveLength(0);
    expect(useBotDraftStore.getState().getDraft(resolveBotDraftScope("bot-a"))).toBeUndefined();

    useBotDraftStore.getState().setDraft(resolveBotDraftScope("bot-a"), "계정2 초안");
    useConnectionStore.getState().setHostMode("normal", "host-2");
    expect(Object.keys(useBotDraftStore.getState().entries)).toHaveLength(0);

    const preLogoutScope = resolveBotDraftScope("bot-a");
    useBotDraftStore.getState().setDraft(preLogoutScope, "로그아웃 전 초안");
    useConnectionStore.getState().setAuth("unauthorized");
    expect(Object.keys(useBotDraftStore.getState().entries)).toHaveLength(0);
    expect(resolveBotDraftScope("bot-a")).toBeNull();

    useBotDraftStore.getState().setDraft(preLogoutScope, "로그아웃 후 쓰기");
    useBotDraftStore.getState().setDraftCaret(preLogoutScope, 3);
    useBotDraftStore.getState().setDraftFocus(preLogoutScope, true);
    useBotDraftStore.getState().clearDraft(preLogoutScope);
    expect(Object.keys(useBotDraftStore.getState().entries)).toHaveLength(0);
  });

  it("isolates stale submit failures using generation and authEpoch so newer drafts or new sessions are never overwritten", () => {
    resetStores();
    const scope = resolveBotDraftScope("bot-a");
    useBotDraftStore.getState().setDraft(scope, "첫 요청 초안", 6, ["report.pdf"]);
    const token1 = useBotDraftStore.getState().beginSubmit(scope);
    expect(useBotDraftStore.getState().getDraft(scope)?.text).toBe("");

    expect(useBotDraftStore.getState().restoreFailedSubmit(scope, token1)).toBe(true);
    expect(useBotDraftStore.getState().getDraft(scope)).toMatchObject({
      text: "첫 요청 초안",
      caret: 6,
      attachments: ["report.pdf"],
    });

    const token2 = useBotDraftStore.getState().beginSubmit(scope);
    useBotDraftStore.getState().setDraft(scope, "다음 글 작성 중");
    expect(useBotDraftStore.getState().restoreFailedSubmit(scope, token2)).toBe(false);
    expect(useBotDraftStore.getState().getDraft(scope)?.text).toBe("다음 글 작성 중");

    useBotDraftStore.getState().clearDraft(scope);
    expect(useBotDraftStore.getState().restoreFailedSubmit(scope, token2)).toBe(false);
    expect(useBotDraftStore.getState().getDraft(scope)?.text).toBe("");

    useBotDraftStore.getState().setDraft(scope, "계정 전환 전 요청");
    const token3 = useBotDraftStore.getState().beginSubmit(scope);
    useConnectionStore.getState().setAccountScope("acct-b");
    expect(
      useBotDraftStore.getState().restoreFailedSubmit(resolveBotDraftScope("bot-a"), token3),
    ).toBe(false);
    expect(useBotDraftStore.getState().getDraft(resolveBotDraftScope("bot-a"))).toBeUndefined();
  });
});
