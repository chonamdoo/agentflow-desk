function SettingsBody({ page, detail, openDetail, navigate, ...props }) {
  if (detail || page === "about") {
    return e.jsx(SettingsDetail.Panel, {
      name: detail || "aboutVersions", values: props.values, set: props.set, navigate,
    });
  }
  const part = { accounts: tT, models: RoleModels, links: nT, devices: sT }[page] || SettingsModal;
  return e.jsx(part, { ...props, page, openDetail });
}

const PreferenceHub = (() => {
  const native = {
    look: ["화면과 언어", wm],
    alerts: ["알림 · 말하기", Sm],
    privacy: ["개인정보 · 기기 권한", ox],
    keys: ["단축키", Nm],
    profile: ["모델 · 계정", Mu],
    safety: ["권한과 안전", ox],
    bots: ["봇 관리", No],
    jobs: ["작업", Rk],
    review: ["코드 리뷰", am],
    memory: ["승인한 기억", rm],
    assistant: ["개인 비서 기기·외부 작업", Yc],
    images: ["이미지 생성", wm],
    usage: ["사용량 · 예산", im],
    links: ["연결", kk],
    device: ["기기", Yc],
    incident: ["안전 · 장애 이력", ox],
    diagnostics: ["문제 해결 정보", Su],
    about: ["앱 정보", L0],
  };
  const apple = {
    look: "일반", alerts: "알림과 음성", safety: "권한 · 프로젝트", jobs: "작업 흐름과 에이전트",
    links: "연결 · 채널", usage: "사용량과 예산", device: "기기와 업데이트",
  };
  const areas = {
    ios: [
      ["개인 설정", "look", "alerts", "privacy", "keys"],
      ["작업 공간", "profile", "review", "memory", "assistant", "images", "safety", "bots", "links", "jobs"],
      ["시스템", "usage", "device", "diagnostics", "about"],
    ],
    android: [
      ["나", "look", "alerts", "privacy", "keys"],
      ["일하기", "profile", "safety", "bots", "jobs", "review", "memory", "usage"],
      ["연결", "links", "device"],
      ["이 서버", "incident", "about"],
    ],
  };
  function groups(platform) {
    if (platform === "web") return settingsGroups;
    return areas[platform].map(([category, ...keys]) => [
      category,
      ...keys.map(key => [key, platform === "ios" && apple[key] || native[key][0], native[key][1]]),
    ]);
  }
  function title(platform, id) {
    return groups(platform).flatMap(group => group.slice(1)).find(item => item[0] === id)?.[1]
      || settingsItems.find(item => item[0] === id)?.[1] || SettingsDetail.pages[id]?.[1]
      || native[id]?.[0] || "설정";
  }
  function List({ platform, query, search, open, live, usage, network, pair }) {
    const keyword = query.trim().toLowerCase();
    const pending = UpdateStatus.available(network.releases);
    const choices = groups(platform).map(([group, ...items]) => [group, ...items.filter(([key, name]) =>
      [group, name, key === "device" && "업데이트 기기 연결", key === "alerts" && "음성 말하기 받아쓰기",
        key === "jobs" && "예약 이어 하기 재시작 팀 실행", key === "safety" && "전송 승인 자율성 스킬 자동 평가", key === "look" && "스킬 선택", key === "about" && "버전 고지"]
        .filter(Boolean).join(" ").toLowerCase().includes(keyword)
    )]).filter(items => items.length > 1);
    return e.jsxs("div", {
      className: "mobilelist preferenceHub", "data-part": "settings-hub",
      children: [
        live && e.jsx(SearchInput, { hint: "설정 검색", value: query, set: search }),
        !live && e.jsx(SettingRow, { title: "기기 연결", icon: sa, onClick: pair }),
        live && choices.map(([category, ...items]) => e.jsxs("section", {
          children: [
            e.jsx("h3", { children: category }),
            items.map(([key, name, icon]) => e.jsx(SettingRow, {
              title: name, icon, onClick: () => open(key),
              children: key === "usage" ? e.jsx(UsageStatus.Indicator, usage)
                : (key === "device" || key === "updates") && e.jsx(UpdateStatus.Indicator, { status: pending }),
            }, key)),
          ],
        }, category)),
        live && !choices.length && e.jsx("p", { role: "status", children: "일치하는 설정이 없어요." }),
      ],
    });
  }
  function NativePage({ page, platform, open, pair, network, values, set, blocked, body }) {
    const row = (title, dest, sub) => e.jsx(SettingRow, { title, sub, onClick: () => open(dest) }, dest);
    const change = (key, label, enabled = false, sub) =>
      e.jsx(SettingRow, { title: label, sub, children: e.jsx(ToggleSwitch, {
        label, on: values[key] ?? enabled, disabled: blocked, update: value => set(key, value),
      }) }, key);
    const choice = (key, label, list) => e.jsx(SettingRow, { title: label, children: e.jsx(SelectField, {
      label, list, index: values[key] || 0, disabled: blocked, set: value => set(key, value),
    }) }, key);
    const status = (label, sub) => e.jsx(SettingRow, { title: label, sub }, label);
    const sections = {
      alerts: () => [
        SettingsSection("알림", [
          change("mute", "알림 잠시 끄기"), change("requests", "확인이 필요한 요청", true),
          change("success", "대화 완료"), row("기기 알림 권한", "privacy"),
        ]),
        SettingsSection("음성 입력", [
          status("녹음 전 안내", NaraVoiceInput.locationText() || "말하기를 누르면 처리 위치와 마이크 권한을 확인할 수 있어요."),
          row("마이크 권한", "privacy"),
        ]),
      ],
      profile: () => [SettingsSection("프로바이더", [row("연결한 계정", "accounts"), row("모델 선택", "models")])],
      device: () => [
        SettingsSection("연결", [
          e.jsx(SettingRow, { title: "기기 연결", icon: sa, onClick: pair }, "pair"),
          status("MacBook Pro", blocked ? "연결 끊김" : "연결됨"),
        ]),
        SettingsSection("관리", [
          e.jsx(UpdateStatus.Entry, {
            status: UpdateStatus.available(network.releases), settings: true, mobile: true, onOpen: () => open("updates"),
          }, "updates"),
          platform === "android" && row("문제 해결 정보", "diagnostics"),
        ]),
      ],
      keys: () => [SettingsSection("외장 키보드", [status("검색", platform === "ios" ? "⌘ F" : "Ctrl F"), status("닫기", "Esc")])],
      privacy: () => [SettingsSection("기기 권한", [
        status("알림", "기기 설정에서 허용 여부를 확인해요."), status("마이크", "처음 녹음할 때 권한을 요청해요."),
        row("문제 해결 정보", "diagnostics"),
      ])],
      memory: () => [SettingsSection("다음 대화에서 사용할 기억", [
        status("승인한 기억이 없어요.", "저장을 승인하면 원문을 확인하고 승인을 철회할 수 있어요."),
      ])],
      images: () => [SettingsSection("이미지 생성", [choice("imageProvider", "생성 엔진", ["기본값", ...providerNames]), choice("imageLimit", "하루 한도", ["설정 안 함", "5장", "10장"])])],
      assistant: () => [SettingsSection("이 기기에서 공유", [
        change("calendar", "선택한 일정"), change("contacts", "선택한 연락처"),
        row("전송 승인", "consent", "외부로 보내기 전에 내용을 확인해요."),
      ])],
      diagnostics: () => [SettingsSection("연결 상태", [
        status("기기", "MacBook Pro"), status("마지막 요청", blocked ? "서버에 연결할 수 없어요." : "정상"),
        status("공유 범위", "진단 정보에서 계정과 대화 본문을 제외해요."),
      ])],
      incident: () => [SettingsSection("안전 · 장애 이력", [
        status(blocked ? "연결이 끊겼어요." : "조치가 필요한 장애가 없어요.", blocked ? "다시 연결되면 기록을 확인해요." : "최근에 확인한 서버 기준이에요."),
      ])],
      jobs: () => [SettingsSection("실행 관리", [row("예약", "schedule"), row("안전 · 장애 이력", "incident")]), body],
      safety: () => [body, SettingsSection("외부 작업", row("전송 승인", "consent"))],
    };
    return sections[page]?.() ?? body;
  }
  function useState(network, platform, openPage) {
    const initial = urlParams.get("pref");
    const entries = groups(platform).flatMap(group => group.slice(1));
    const inMenu = entries.some(row => row[0] === initial);
    const elsewhere = id => ["usage", "updates", "bots", "schedule", "consent"].includes(id);
    const first = inMenu && elsewhere(initial) ? initial : "";
    const [trail, setTrail] = React.useState(() =>
      platform === "web" && ["suggestFollowup","readReply"].includes(initial) ? [SettingsDetail.pages[initial][0], initial] :
      inMenu && !first ? [initial] : []);
    const [query, search] = React.useState("");
    const [focus, setFocus] = React.useState(null);
    const [login, setLogin] = React.useState(null);
    const [accounts, saveAccounts] = network.accounts;
    NaraAccountFlow.useLogin(login,setLogin,accounts,network.blocked);
    const [external, setExternal] = React.useState(first);
    React.useLayoutEffect(() => { if (first) openPage(first); }, [first, openPage]);
    const page = trail.at(-1);
    const returnTo = () => {
      if (login) setLogin(null);
      else if (focus !== null) setFocus(null);
      else if (page) setTrail(prev => prev.slice(0, -1));
      else return false;
      return true;
    };
    const open = id => {
      if (elsewhere(id)) {
        setExternal(id);
        openPage(id);
      } else {
        setFocus(null);
        setLogin(null);
        setTrail(prev => [...prev, id]);
      }
    };
    function restore(id) {
      if (!external || id !== external) return false;
      setExternal("");
      openPage("prefs");
      return true;
    }
    const { preferences: [values, save], appearance: [theme, setTheme] } = network;
    const props = {
      network, values, set: (k,v) => save(current => ({...current, [k]:v})), theme, setTheme,
      botList: network.botList, accounts, login, setLogin, focus, setFocus, narrow: true, blocked: network.blocked,
      update: next => saveAccounts(prev => replaceAt(prev, focus, next)),
      extend: () => saveAccounts(prev => [...prev, []]), go: open, openDetail: open,
      navigate: open, width: innerWidth,
    };
    function render({ usage, live, pair, select, choose, currentModel }) {
      if (!page) return e.jsx(List, { platform, query, search, open, live, usage, network, pair });
      const body = e.jsx(SettingsBody, { ...props, page, setThread: select, choose, currentModel,
        detail: Object.hasOwn(SettingsDetail.pages, page) ? page : "" });
      return e.jsx("div", { className: "setcontent compactSettings " + page, "data-settings-page": page,
        children: platform === "web" && page !== "incident" ? body : e.jsx(NativePage, { ...props, page, platform, open, pair, body }) }, page);
    }
    return { title: title(platform, page), page, query, returnTo, restore, render, open };
  }
  return { groups, title, List, NativePage, useState };
})();
