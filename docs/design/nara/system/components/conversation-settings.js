const ConversationSettings = (() => {
  const choices = {
    manual: ["직접 계속", "알림 없이 멈춰요. 직접 메시지를 보내면 이어서 작업해요."],
    notify: ["알림만", "알림을 보낸 뒤에도 직접 이어갈 때까지 기다려요."],
    auto_resume: ["자동으로 계속", "예약된 작업을 자동으로 이어가요. 모델을 다시 호출해 비용이 들 수 있어요."],
  };
  const presets = {
    fresh: ["새로 설치", "notify", true],
    existing_on: ["이전에 켬", "auto_resume", true],
    existing_off: ["이전에 끔", "manual", false],
    unknown: ["이전 설정 확인 불가", "manual", false],
  };
  const servers = { supported: "새 서버", legacy: "구형 서버", offline: "연결 끊김", denied: "저장 거절" };
  function sample(params) {
    const preset = params.get("preset");
    const [, mode, retry] = presets[Object.hasOwn(presets, preset) ? preset : "fresh"];
    const server = params.get("server");
    const split = server !== "legacy";
    return {
      withheld: preset === "unknown" && split,
      policy: split,
      notify: split,
      mode: split ? mode : undefined,
      retry,
      offline: server === "offline",
      denied: server === "denied",
    };
  }
  function Policy({ values, set, server }) {
    const [error, report] = React.useState("");
    const split = server.policy && server.notify && Object.hasOwn(choices, server.mode);
    const mode = values._resumeMode ?? server.mode;
    const update = (key, value) => {
      if (server.offline) return;
      if (server.denied) {
        report("설정을 바꾸려면 소유자 권한이 필요해요. 이전 설정을 유지했어요.");
        return;
      }
      report("");
      set(key, value);
    };
    const retry = split ? "일시 오류가 나면 다시 시도" : "다시 시도하고 작업 이어가기";
    const attributes = {className:"naraLimitAccessRoot", "data-review":"limitPolicy", "data-testid":"limit-policy-" + (server.withheld ? "unavailable" : split ? "supported" : "legacy")};
    if (server.withheld) return SettingsSection("작업 이어가기", e.jsx(SettingRow, { title: "이전 설정을 확인할 수 없어요", sub: "설정을 확인할 때까지 작업을 자동으로 이어가지 않아요." }), null, attributes);
    const warning = server.offline ? "연결이 끊겼어요. 다시 연결되면 바꿀 수 있어요." : error;
    return SettingsSection(
      "작업 이어가기",
      e.jsxs(e.Fragment, {
        children: [
          e.jsx(SettingRow, {
            title: retry,
            sub: split
              ? "서버가 잠시 바쁘거나 연결이 끊겼을 때만 다시 시도해요."
              : "이 서버에서는 일시 오류와 한도 해제 후 자동 실행을 함께 설정해요. 자동 실행 시 비용이 들 수 있어요.",
            children: e.jsx(ToggleSwitch, {
              label: retry,
              on: values._autoRetry ?? server.retry,
              disabled: server.offline,
              update: (value) => update("_autoRetry", value),
            }),
          }),
          split && e.jsx(SettingRow, {
            title: "한도가 풀리면",
            sub: e.jsx("span", { role: "status", children: choices[mode][1] }),
            children: e.jsx(SelectField, {
              label: "한도가 풀리면",
              disabled: server.offline,
              index: Object.keys(choices).indexOf(mode),
              list: Object.values(choices).map(([label]) => label),
              set: (index) => update("_resumeMode", Object.keys(choices)[index]),
            }),
          }),
          warning && e.jsx("small", { role: "status", className: "settingWarning", children: warning }),
        ],
      }),
      null,
      attributes,
    );
  }
  function Panel({ values, set, server = sample(urlParams), detail, followup = true }) {
    const show = values._showFollowups ?? true;
    return e.jsxs(e.Fragment, {
      children: [
        followup && SettingsSection("대화 입력", e.jsxs(e.Fragment, {
          children: [
            e.jsx(SettingRow, {
              title: "다음 질문 제안 표시",
              children: e.jsx(ToggleSwitch, { label: "다음 질문 제안 표시", on: show, update: v => set("_showFollowups", v) }),
            }),
            e.jsx(SettingRow, {
              title: "제안을 누르면 바로 보내기",
              sub: values._sendFollowups ? "제안을 누르면 모델에 바로 요청해요." : undefined,
              children: e.jsx(ToggleSwitch, { label: "제안을 누르면 바로 보내기", disabled: !show, on: values._sendFollowups ?? false, update: v => set("_sendFollowups", v) }),
            }),
            detail && e.jsx(SettingRow, {
              title: "보조 모델과 추가 요청",
              onClick: () => detail("suggestFollowup"),
            }),
          ],
        })),
        SettingsSection("긴 대화", e.jsx(SettingRow, {
          title: "이전 대화 요약",
          children: e.jsx(SelectField, {
            list: ["80% 차면", "70% 차면", "기본값"],
            label: "이전 대화 요약",
            index: values._summary ?? 0,
            set: v => set("_summary", v),
          }),
        })),
        e.jsx(Policy, { values, set, server }),
      ],
    });
  }
  return { choices, presets, servers, sample, Panel, Policy };
})();
