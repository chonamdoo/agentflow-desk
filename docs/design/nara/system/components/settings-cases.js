const SettingsCases = (() => {
  const definitions = {
    limitView: ["보기", { settings: "대화 설정", card: "대화 속 한도 카드" }],
    server: ["연결", ConversationSettings.servers],
    preset: ["이전 설정", Object.fromEntries(Object.entries(ConversationSettings.presets).map(([id, [label]]) => [id, label]))],
    card: ["예약", { auto_scheduled: "자동 실행 예약", notify_scheduled: "알림만 예약", running: "이미 실행 중", unknown: "시각 미상", cancel_failed: "취소 실패", cancelled: "한 건 취소", legacy: "구형 서버" }],
    forkCase: ["분기", { remote_diff: "원본과 원격이 다름", uncommitted: "미커밋 변경", running_blocked: "원본 작업 중", turn_restore: "특정 답변 시점", busy_turn_head: "폴더 사용 중", lookup_failed: "조회 실패", state_changed: "조건 변경" }],
    forkChange: ["확인 직후", { stable: "그대로", after: "조건 다시 확인" }],
    labelExample: ["문구", { regular: "기본 길이", long: "긴 제목과 설명", token: "공백 없는 긴 이름" }],
    noticeServer: ["서버", { current: "일반 완료 분리", legacy: "구형 서버" }],
    noticeInstall: ["설치", { new: "신규", legacy: "기존 또는 불명" }],
    noticeSave: ["저장", NotificationSave.examples],
    noticeLog: ["저장 상세", { hidden: "숨김", visible: "요청 확인" }],
    saveExample: ["저장", { normal: "정상", denied: "거절" }],
    voiceExample: ["받아쓰기", { ready: "기본", language: "한국어 미지원", remote: "원격", denied: "마이크 거절", cancelled: "다운로드 취소", late: "늦은 결과" }],
    assistView: ["위치", { settings:"설정", chat:"대화" }],
    assistantMode: ["보조 모델", { default:"기본", supported:"지원", unsupported:"미지원", auto:"자동" }],
    suggestions: ["제안 표시", { on:"켬", off:"끔" }],
    suggestJob: ["추가 요청", { on:"허용", off:"끄기" }],
    suggestSend: ["클릭", { draft:"초안", send:"바로 보내기" }],
    suggestState: ["결과", { ready:"새 제안", cached:"기존 제안", failed:"생성 실패" }],
    speechState: ["읽기", { ready:"대기", playing:"재생", stopped:"정지", quiet:"조용한 시간", unfocused:"다른 창", failed:"요약 실패", unsupported:"음성 미지원" }],
    autoRead: ["자동으로 읽기", { off:"끔", on:"켬" }],
    readLength: ["읽을 분량", { summary:"긴 글 요약", full:"전체 글" }],
    readText: ["답변", { long:"긴 글", short:"짧은 글" }],
    readEngine: ["음성", { browser:"브라우저", external:"외부 합성" }],
    usageView: ["위치", { auto: "기본", limits: "한도 목록", detail: "시각 펼침", alert: "대화 알림" }],
    deviceTz: ["기기 시각", { auto: "기본", "Asia/Seoul": "서울", "America/New_York": "뉴욕", UTC: "UTC" }],
    serverTz: ["서버 시각", { auto: "기본", "Asia/Seoul": "서울", "America/New_York": "뉴욕", UTC: "UTC" }],
    groupMode: ["정렬", { provider: "프로바이더별", account: "계정별" }],
    usagePreset: ["잔여량", { normal: "일반", midnight: "자정", dst: "서머타임", scheduled: "예약 지연" }],
    scenario: ["정보", { normal: "같은 버전", split: "버전 차이", offline: "연결 끊김", readonly: "읽기 전용", notice_missing: "고지 누락", notice_unsupported: "고지 미지원", notice_mismatch: "고지 버전 차이" }],
    notif: ["알림 권한", { granted: "허용", denied: "거부" }],
    perm: ["권한", { capped_session: "상한 적용", project_override: "프로젝트 예외", pm_role: "관리 역할", unattended: "무인 실행", unavailable: "확인 불가" }],
  };
  function register(owner, initial, refresh) {
    const selects = new Map();
    for (const [key, [caption, values]] of Object.entries(definitions)) {
      const select = document.createElement("select");
      select.setAttribute("aria-label", caption + " 시안");
      for (const [value, label] of Object.entries(values)) select.add(new Option(caption + " · " + label, value));
      const previous = initial.get(key === "usagePreset" ? "preset" : key)
        ?? (key === "noticeSave" && (initial.get("state") === "edge" || initial.get("saveExample") === "denied") ? "denied" : null);
      if (Object.hasOwn(values, previous)) select.value = previous;
      select.onchange = refresh;
      owner.append(select);
      selects.set(key, select);
    }
    function keys(id) {
      if (id === "forkConfirm") return ["forkCase", "forkChange"];
      if (id === "prefs") return ["labelExample"];
      if (id === "noti") return ["labelExample", "noticeServer", "noticeInstall", "noticeSave", "noticeLog"];
      if (id === "look") return ["saveExample"];
      if (id === "voiceSettings") return ["voiceExample"];
      if (id === "aboutVersions" || id === "aboutHelp") return ["scenario"];
      if (id === "suggestFollowup") return ["assistView", "assistantMode", "suggestions", "suggestJob", "suggestSend", "suggestState"];
      if (id === "readReply") return ["assistView", "speechState", "autoRead", "readLength", "readText", "readEngine"];
      if (id === "usageTime") return ["usagePreset", "usageView", "deviceTz", "serverTz", "groupMode"];
      if (id === "permissionScope") return ["perm"];
      if (id === "limitPolicy" || id === "conversation")
        return selects.get("limitView").value === "card" ? ["limitView", "card", "notif"] : ["limitView", "server", "preset"];
      return [];
    }
    function apply(id, params) {
      const active = keys(id);
      if (id === "noti") params.delete("state");
      for (const [key, select] of selects) {
        select.hidden = !active.includes(key);
        if (key === "preset" && id === "usageTime") continue;
        if (key === "usagePreset" && id !== "usageTime") continue;
        const option = key === "usagePreset" ? "preset" : key;
        if (select.hidden || select.selectedIndex === 0) params.delete(option);
        else params.set(option, select.value);
      }
      owner.hidden = !active.length;
    }
    return { apply, openSettings() { selects.get("limitView").value = "settings"; refresh(); } };
  }
  return { definitions, register };
})();
