const AssistantExamples = (() => {
  const h = React.createElement;
  const isWeb = urlParams.has("web") || urlParams.get("phone") === "web";
  const chat = urlParams.get("assistView") === "chat";
  const review = urlParams.get("settingsReview");
  const prompts = ["검색 속도는 얼마나 빨라졌어?", "변경한 파일을 보여 줘", "남은 점검 항목을 정리해 줘"];
  const modes = { auto: "자동", supported: "지원하는 모델", unsupported: "미지원 모델" };
  const options = {
    _assistantMode: urlParams.get("assistantMode") || (urlParams.get("state") === "edge" ? "unsupported" : "supported"),
    _showFollowups: urlParams.get("suggestions") !== "off",
    _sendFollowups: urlParams.get("suggestSend") === "send",
    _jobFollowups: urlParams.get("suggestJob") !== "off",
    _jobTitles: true,
    _autoRead: urlParams.get("autoRead") === "on",
    _readLength: urlParams.get("readLength") || "summary",
    _readEngine: urlParams.get("readEngine") || "browser",
  };
  function summary(settings) {
    const mode = settings._assistantMode;
    if (!settings._showFollowups) return ["꺼짐", "제안을 표시하지 않고 새 제안도 요청하지 않아요."];
    if (!settings._jobFollowups) return ["요청 꺼짐", "이미 받은 제안만 표시해요."];
    if (mode === "auto") return ["자동", "첫 메시지로 제목을 만들고 새 제안은 요청하지 않아요."];
    if (mode === "unsupported") return ["준비 필요", "이 모델은 제안을 만들 수 없어요. 지원하는 모델을 직접 골라 주세요."];
    return ["사용 가능", "답변이 끝나면 보조 모델에 답변을 보내 제안을 최대 4개까지 받아요. 추가 비용이 들 수 있어요."];
  }
  function counts(settings, status) {
    const old = status === "cached";
    const request = settings._showFollowups && settings._jobFollowups && settings._assistantMode === "supported" && !old;
    return { requests: Number(request), suggestions: old ? 2 : request && status !== "failed" ? 3 : 0 };
  }
  const SAMPLE_SHORT = "메시지를 저장할 때 검색 색인도 갱신해요. 삭제한 메시지는 결과에서 빠져요.";
  const SAMPLE_LONG_MD = [
    "# 대화 검색",
    "검색할 때마다 전체 대화를 다시 읽던 부분을 고쳤어요. 이제 메시지를 저장할 때 검색 색인도 갱신합니다. 삭제한 메시지는 결과에 남지 않아요. 저장 시각이 같은 글 두 개가 있을 때에도 둘 다 검색되는지 확인했어요.",
    "```\nlet approved = true\n```",
    "모든 대화를 새로 불러왔을 때도 확인했어요. 대화가 많아도 새 글부터 순서대로 찾을 수 있어요. 느린 연결에서도 결과를 읽을 수 있게 기존 목록을 유지합니다. 한 번 읽은 대화는 서버를 다시 기다리지 않고 읽을 수 있습니다.",
  ].join("\n\n");
  const stripForSpeechPlain = md => md
    .replace(/```[\s\S]*?```/g, " ")
    .replace(/^#{1,6}\s+/gm, "")
    .replace(/\s+/g, " ")
    .trim();

  const extractSentences220 = plain => {
    const sents = plain.match(/[^.!?]+[.!?]+(\s|$)|[^.!?]+$/g) || [];
    let out = "";
    let count = 0;
    for (const raw of sents) {
      const s = raw.trim();
      if (!s) continue;
      const next = out ? `${out} ${s}` : s;
      if (next.length > 220 || count >= 2) break;
      out = next;
      count += 1;
    }
    return out || `${plain.slice(0, 217)}...`;
  };

  const speechStatus = () => urlParams.get("speechState") || "ready";
  const block = state => ({
    quiet: "조용한 시간이라 자동으로 읽지 않아요.",
    unfocused: "창이 뒤에 있어 자동으로 읽지 않아요.",
    unsupported: "선택한 음성을 사용할 수 없어요. 다른 음성을 직접 선택해 주세요.",
    failed: "본문을 요약하지 못했어요. 다른 음성 서비스로 보내지 않았어요.",
    stopped: "읽기를 멈췄어요. 이미 보낸 요청은 비용이 들 수 있어요.",
  })[state];
  function payload(settings, raw) {
    const text = stripForSpeechPlain(raw);
    const extract = settings._readLength === "summary" && text.length > 220;
    const selected = extract ? extractSentences220(text) : text;
    return { original: extract ? raw : "", selected, external: settings._readEngine === "external" ? selected : "" };
  }
  function Panel({ name, values, set }) {
    const read = name === "readReply";
    const settings = { ...options, ...values };
    const status = speechStatus();
    const toggle = (key, label, sub, disabled = false) => h(SettingRow, { title: label, sub },
      h(ToggleSwitch, { label, on: settings[key], disabled, update: v => set(key, v) }));
    const select = (key, label, choices, sub) => h(SettingRow, { title: label, sub },
      h(SelectField, { list: Object.values(choices), label, index: Math.max(0, Object.keys(choices).indexOf(settings[key])),
        set: v => set(key, Object.keys(choices)[v]) }));
    const [title, message] = summary(settings);
    const transmission = payload(settings, urlParams.get("readText") === "short" ? SAMPLE_SHORT : SAMPLE_LONG_MD);
    const content = read ? !isWeb
      ? SettingsSection("답변 읽기", h(SettingRow, { title: "웹에서 사용할 수 있어요", sub: "웹 대화에서 답변 메뉴를 열어 한 번 읽거나 멈출 수 있어요." }))
      : h(React.Fragment, null,
          SettingsSection("재생", h(React.Fragment, null,
            toggle("_autoRead", "답변이 끝나면 읽기", "꺼져 있어도 답변 메뉴에서 한 번 읽을 수 있어요."),
            select("_readLength", "읽을 분량", {summary:"긴 글 요약", full:"전체 글"}, "요약할 때 연결 서버에 원문을 보내요. 서버가 두 문장까지 추립니다."),
            select("_readEngine", "사용할 음성", {browser:"브라우저", external:"외부 합성"}, "외부 합성을 고르면 읽을 내용이 음성 서비스로 넘어가고 비용이 들 수 있어요."))),
          SettingsSection("자동으로 읽지 않을 때", h(React.Fragment, null,
            h(SettingRow, { title:"조용한 시간 또는 다른 창 사용 중", sub:"직접 누른 답변만 한 번 읽어요." }),
            block(status) && h(SettingRow, { title:block(status) }))),
          SettingsSection("전송할 내용", h(React.Fragment, null,
            h(SettingRow, { title:"연결 서버", sub: transmission.original ? "긴 답변 원문을 보내요. 요약에 모델을 쓰지 않아요." : "요약 요청 없음" }),
            h(SettingRow, { title:"외부 음성 서비스", sub: transmission.external ? "읽을 글만 보내요. 이미 보낸 요청은 정지 후에도 요금이 발생할 수 있어요." : "외부 합성 요청 없음" }))))
      : h(React.Fragment, null,
          SettingsSection("보조 모델", h(React.Fragment, null,
            select("_assistantMode", "모델 선택", modes, "제목과 다음 질문에만 적용해요. 대화 모델은 그대로 유지해요."),
            toggle("_jobTitles", "제목 만들기", "직접 바꾼 제목은 그대로 유지해요."),
            toggle("_jobFollowups", "다음 질문 만들기", "허용하면 보조 모델에 추가 요청을 보낼 수 있어요."))),
          SettingsSection("다음 질문", h(React.Fragment, null,
            toggle("_showFollowups", "다음 질문 제안 표시"),
            toggle("_sendFollowups", "제안을 누르면 바로 보내기", settings._sendFollowups ? "누르면 새 메시지가 한 번 전송돼요." : "입력창에 초안으로 넣어요.", !settings._showFollowups),
            h(SettingRow, { title, sub:message }))));
    return h("div", { className:"nsa-root", "data-part":"assistant-settings", "data-review":name }, content);
  }
  let current = options;
  let playing;
  function stop() {
    if (!playing) return;
    playing.removeAttribute("data-reading");
    playing = null;
  }
  function menuItems(answer, text, toast) {
    if (!isWeb) return [];
    const start = () => {
      stop();
      const reason = speechStatus();
      if (reason === "unsupported" || (reason === "failed" && payload(current, text).original)) {
        toast(block(reason), "error");
        return;
      }
      playing = answer;
      answer.setAttribute("data-reading", "playing");
      toast("이 답변만 읽어요. 자동 읽기 설정은 유지합니다.");
    };
    return [
      { id: "msg-read", label: "지금 한 번 읽기", disabled: playing === answer, run: start },
      { id: "msg-stop-read", label: "읽기 정지", disabled: playing !== answer, run: () => { stop(); toast(block("stopped")); } },
    ];
  }
  function useSession(network) {
    const [thread] = network.conversation;
    const [settings] = network.preferences;
    current = { ...options, ...settings };
    React.useEffect(() => stop, [thread]);
  }
  function Chat({ network, models, write, draft, blocked }) {
    const settings = { ...options, ...network.preferences[0] };
    const [thread] = network.conversation;
    const answer = React.useRef(null);
    const read = review === "readReply";
    const state = speechStatus();
    const status = urlParams.get("suggestState") || "ready";
    const record = counts(settings, status);
    const sent = (network.demo.history[thread] || []).length;
    const used = React.useRef(false);
    const visible = chat && thread === defaultThreadTitle;
    const speaking = read && isWeb && visible && (state === "playing" || (settings._autoRead && !block(state)));
    React.useEffect(() => {
      const el = answer.current;
      if (!el || !speaking) return;
      stop();
      playing = el;
      el.setAttribute("data-reading", "playing");
      return () => { if (playing === el) stop(); };
    }, [speaking]);
    if (!visible) return null;
    if (read) {
      if (!isWeb) return null;
      const long = urlParams.get("readText") !== "short";
      return h("div",{ className:"nsa-root", "data-review":review },
        h("div", { className:"response readingExample", ref:answer },
          h("div",{ className:"speaker" },h(BotFace,{id:0}),"한결",h("time",null,"오후 1:14")),
          h("div", { className:"prose" }, long ? SAMPLE_LONG_MD.split("\n\n").map((part,index) =>
            part.startsWith("```") ? h("pre",{ key:index },part.split("\n")[1]) : h("p",{ key:index },part.replace(/^# /,""))) : SAMPLE_SHORT),
          h(Button,{ className:"textAction",onClick:()=>window.naraAnswerMenu?.(answer.current),children:"답변 메뉴" })),
        block(state) && h("small",{role:"status"},block(state)));
    }
    if (review !== "suggestFollowup" || sent) return null;
    const send = prompt => {
      if (used.current || blocked || models.busy) return;
      if (!settings._sendFollowups) {
        const text = draft.trim();
        write(!text ? prompt : text.endsWith(prompt) ? draft : draft + "\n" + prompt);
        requestAnimationFrame(() => document.querySelector('.composer textarea,textarea[aria-label="메시지"]')?.focus({preventScroll:true}));
        return;
      }
      used.current = true;
      models.send();
      network.demo.saveHistory(prev => ({ ...prev, [thread]: [...(prev[thread] || []), SentMessage.create(prompt)] }));
    };
    return h("div", { className:"nsa-root followupChoices", "data-review":review },
      settings._showFollowups && record.suggestions > 0 && h(React.Fragment, null,
        h("small", null, settings._sendFollowups ? "질문을 누르면 바로 보내요" : "질문을 누르면 입력창에 넣어요"),
        prompts.slice(0,record.suggestions).map(prompt => h(Button, { key:prompt, disabled:blocked || models.busy, className:"textAction", onClick:()=>send(prompt) }, prompt))),
      status === "failed" && record.requests > 0 && h("small", { role:"status" },"다음 질문을 만들지 못했어요. 계속 대화할 수 있어요."));
  }
  return { Panel, summary, counts, payload, options, modes, SAMPLE_SHORT, SAMPLE_LONG_MD, menuItems, Chat, useSession };
})();
