(() => {
  const params = new URLSearchParams(window.naraParams || "");
  const scene = params.get("onboarding");
  if (!scene) return;
  const surface = params.get("phone") ? "phone" : params.get("web") ? "web" : "mac";
  const reopened = scene === "reopen";
  const steps = [
    { id: "tools", name: "도구 연결", title: "사용할 도구를 연결하세요", hint: "구독 중인 도구 하나만 준비되면 시작할 수 있어요." },
    { id: "extras", name: "음성·알림", title: "음성과 알림을 고르세요", hint: "나중에 설정에서 바꿀 수 있어요." },
    { id: "project", name: "첫 프로젝트", title: "첫 프로젝트를 추가하세요", hint: "추가하면 그 프로젝트의 새 대화가 바로 열려요." },
  ].filter(step => surface !== "mac" || step.id !== "extras");
  const tools = {
    claude: { name: "Claude Code", login: "claude auth login", install: "npm install -g @anthropic-ai/claude-code" },
    codex: { name: "Codex", login: "codex login", install: "npm install -g @openai/codex" },
    agy: { name: "Antigravity (agy)", login: "agy", install: "curl -fsSL https://antigravity.google/install.sh | sh" },
    grok: { name: "Grok Build", login: "grok login", install: "curl -fsSL https://x.ai/cli/install.sh | bash" },
  };
  const order = ["ready", "deferred", "login", "broken", "missing", "unknown", "checking"];
  const labels = {
    ready: "준비됨", deferred: "세션 시작 시 확인", login: "로그인 필요", broken: "깨진 설치",
    missing: "미설치", unknown: "확인하지 못함", checking: "확인 중",
  };
  const actions = { login: "로그인", broken: "다시 설치", missing: "설치" };
  const all = value => Object.fromEntries(Object.keys(tools).map(id => [id, value]));
  const found = scene === "none" ? all("missing") : { claude: "missing", codex: "ready", agy: "login", grok: "broken" };
  const startStep = { extras: "extras", project: "project", added: "project", saveError: "project" }[scene] || "tools";
  const state = {
    step: Math.max(0, steps.findIndex(step => step.id === startStep)),
    checks: scene === "checking" ? all("checking") : scene === "statusError" ? all("unknown") : { ...found },
    statusFailed: scene === "statusError",
    open: "",
    note: "",
    project: ["added", "saveError"].includes(scene) ? "우리 동네 지도" : "",
    readAloud: false,
    notify: false,
    saving: false,
    saveFailed: scene === "saveError",
  };
  const paths = {
    ready: "M5 12.5l4.5 4.5L19 7.5",
    login: "M12 7v6M12 16.5v.5",
    broken: "M7 7l10 10M17 7L7 17",
    down: "M6 9.5l6 6 6-6",
    folder: "M3.5 7.5a2 2 0 0 1 2-2h4l2 2.5h7a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z",
    refresh: "M19.5 12a7.5 7.5 0 1 1-2.2-5.3M19.5 4v4h-4",
    mic: "M12 4a2.5 2.5 0 0 1 2.5 2.5v5a2.5 2.5 0 0 1-5 0v-5A2.5 2.5 0 0 1 12 4zM6.5 11.5a5.5 5.5 0 0 0 11 0M12 17v3",
    volume: "M4.5 10v4h3l4 3.5v-11l-4 3.5zM15.5 9.5a3.5 3.5 0 0 1 0 5M18 7a7 7 0 0 1 0 10",
    bell: "M6.5 16.5V11a5.5 5.5 0 0 1 11 0v5.5l1.5 1.5h-14zM10 20.5h4",
  };
  const icon = name => {
    const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    svg.setAttribute("viewBox", "0 0 24 24");
    svg.setAttribute("aria-hidden", "true");
    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", paths[name] || "");
    svg.append(path);
    return svg;
  };
  const make = (tag, className, ...children) => {
    const node = document.createElement(tag);
    if (className) node.className = className;
    node.append(...children.filter(child => child !== null && child !== undefined && child !== false && child !== ""));
    return node;
  };
  const button = (text, className, onClick, options = {}) => {
    const node = make("button", className, text);
    node.type = "button";
    node.disabled = Boolean(options.disabled);
    if (options.id) node.dataset.action = options.id;
    if (options.pressed !== undefined) {
      node.setAttribute("role", "switch");
      node.setAttribute("aria-checked", String(options.pressed));
    }
    if (options.expanded !== undefined) node.setAttribute("aria-expanded", String(options.expanded));
    if (options.label) node.setAttribute("aria-label", options.label);
    node.addEventListener("click", onClick);
    return node;
  };
  const root = make("div", "onb");
  root.dataset.surface = surface;
  root.dataset.testid = "onboarding";
  root.setAttribute("role", "main");
  root.setAttribute("aria-label", "초기 설정");
  const live = make("p", "onbLive");
  live.setAttribute("role", "status");
  let shell = null;
  let timer = 0;
  const readyCount = () => Object.values(state.checks).filter(value => value === "ready").length;
  const showModal = HTMLDialogElement.prototype.showModal;
  const waiting = new Set();
  HTMLDialogElement.prototype.showModal = function () {
    if (root.isConnected && !root.contains(this)) waiting.add(this);
    else showModal.call(this);
  };
  const hideShell = hidden => {
    if (!shell) return;
    shell.inert = hidden;
    shell.style.visibility = hidden ? "hidden" : "";
  };
  const leave = message => {
    hideShell(false);
    root.remove();
    waiting.forEach(dialog => dialog.isConnected && showModal.call(dialog));
    waiting.clear();
    live.textContent = message;
    document.body.append(live);
    const field = document.querySelector("textarea");
    if (field && !reopened) field.focus();
  };
  const finish = () => {
    if (state.saving) return;
    state.saving = true;
    state.saveFailed = false;
    render("save");
    timer = setTimeout(() => {
      state.saving = false;
      leave(state.project ? `${state.project} 프로젝트의 새 대화를 열었어요.` : "새 대화를 열었어요.");
    }, 350);
  };
  const go = step => {
    state.step = Math.min(steps.length - 1, Math.max(0, step));
    state.open = "";
    state.note = "";
    render("title");
  };
  const recheck = () => {
    state.statusFailed = false;
    state.open = "";
    state.checks = all("checking");
    state.note = "";
    render("recheck");
    timer = setTimeout(() => {
      state.checks = { ...found };
      state.note = "도구 상태를 다시 확인했어요.";
      render("recheck");
    }, 350);
  };
  const toolDetail = (id, status) => {
    const tool = tools[id];
    const command = status === "login" ? tool.login : tool.install;
    const note = text => () => {
      state.note = text;
      render("keep");
    };
    return make("div", "onbDetail",
      status === "broken" && make("p", "", "파일은 있지만 실행되지 않아요. 다시 설치하거나 남은 파일을 직접 지우세요. 앱은 이 파일을 바꾸지 않아요."),
      status === "broken" && make("code", "onbPath", "[끊긴 링크] /opt/homebrew/bin/grok — 없는 파일을 가리킵니다 (/opt/homebrew/lib/node_modules/grok/cli.js)"),
      make("div", "onbCommand",
        make("code", "", command),
        make("span", "onbTools",
          button("명령 복사", "onbSoft", note("명령을 복사했어요."), { id: "copy" }),
          button("터미널에서 열기", "onbSoft", note("터미널을 열었어요. 끝나면 다시 확인을 누르세요."), { id: "terminal" }))));
  };
  const toolRow = id => {
    const status = state.checks[id];
    const expanded = state.open === id;
    const action = actions[status];
    const mark = make("span", "onbMark", icon(status));
    const row = make("li", "onbRow", make("div", "onbLine", mark,
      make("div", "onbName", make("b", "", tools[id].name), make("small", "", status === "ready" ? "준비됨 · 개인 계정" : labels[status])),
      action && button(make("span", "", action), "onbSoft", () => {
        state.open = expanded ? "" : id;
        render("keep");
      }, { id: `tool-${id}`, expanded, label: `${tools[id].name} ${action}` })));
    if (action) row.querySelector("button").append(icon("down"));
    row.dataset.state = status;
    row.dataset.tool = id;
    if (expanded) row.append(toolDetail(id, status));
    return row;
  };
  const alertBox = (title, text, action) => {
    const box = make("div", "onbAlert", make("div", "", make("b", "", title), make("p", "", text)), action);
    box.setAttribute("role", "alert");
    return box;
  };
  const toolsStep = () => {
    const ids = Object.keys(tools).sort((a, b) => order.indexOf(state.checks[a]) - order.indexOf(state.checks[b]));
    const checking = Object.values(state.checks).includes("checking");
    const summary = checking ? "설치와 로그인 상태를 확인하고 있어요."
      : state.statusFailed ? "아래 도구의 상태를 아직 몰라요."
        : readyCount() ? `준비된 도구 ${readyCount()}개`
          : "준비된 도구가 없어요. 건너뛰고 나중에 연결해도 돼요.";
    const refresh = button("다시 확인", "onbQuiet", recheck, { id: "recheck", disabled: checking });
    refresh.prepend(icon("refresh"));
    return [
      state.statusFailed && alertBox("도구 상태를 확인하지 못했어요", "서버 연결을 확인한 뒤 다시 확인을 누르세요."),
      make("ul", "onbCard", ...ids.map(toolRow)),
      make("div", "onbSummary", make("span", "", state.note || summary), refresh),
    ];
  };
  const extrasStep = () => {
    const row = (name, title, text, control) => make("li", "onbRow", make("div", "onbLine",
      make("span", "onbMark", icon(name)), make("div", "onbName", make("b", "", title), make("small", "", text)), control));
    const toggle = key => {
      const node = button(make("i", ""), "switch", () => {
        state[key] = !state[key];
        render("keep");
      }, { id: key, pressed: state[key], label: key === "notify" ? "브라우저 알림" : "답변 읽어 주기" });
      return node;
    };
    return [make("ul", "onbCard",
      row("mic", "음성 받아쓰기", "이 브라우저에서 쓸 수 있어요", make("small", "onbGood", "사용 가능")),
      row("volume", "답변 읽어 주기", "다른 탭에 있을 때 끝난 답변을 읽어요", toggle("readAloud")),
      row("bell", "브라우저 알림", "답이 필요하거나 작업이 끝나면 알려요", toggle("notify")))];
  };
  const projectStep = () => {
    if (state.project) {
      const row = make("li", "onbRow", make("div", "onbLine", make("span", "onbMark", icon("ready")),
        make("div", "onbName", make("b", "", state.project), make("small", "", "~/Projects/우리 동네 지도"))));
      row.dataset.state = "ready";
      return [make("ul", "onbCard", row)];
    }
    return [make("div", "onbCard onbEmpty", icon("folder"), make("b", "", "아직 프로젝트가 없어요"),
      make("p", "", "폴더를 고르거나, 저장소 주소를 넣거나, 이름만 정해 새로 만들 수 있어요."))];
  };
  const openPicker = () => {
    const dialog = make("dialog", "onbDialog");
    dialog.setAttribute("aria-label", "프로젝트 추가");
    const input = make("input", "");
    input.setAttribute("aria-label", "프로젝트 이름");
    input.placeholder = "예: 우리 동네 지도";
    const add = name => {
      state.project = name;
      dialog.close();
      finish();
    };
    const create = button("새로 만들기", "primary", () => add(input.value.trim()), { id: "create", disabled: true });
    input.addEventListener("input", () => { create.disabled = !input.value.trim(); });
    input.addEventListener("keydown", event => {
      if (event.key === "Enter" && !event.isComposing && input.value.trim()) add(input.value.trim());
    });
    dialog.append(make("h2", "", "프로젝트 추가"), input, make("div", "onbDialogActions",
      button("폴더 선택", "onbSoft", () => add("agentflow-desk"), { id: "folder" }),
      button("저장소 가져오기", "onbSoft", () => add("nara-mobile"), { id: "clone" })),
    make("div", "onbDialogActions end", button("취소", "onbQuiet", () => dialog.close()), create));
    dialog.addEventListener("close", () => {
      dialog.remove();
      root.querySelector("[data-action=next]")?.focus();
    });
    root.append(dialog);
    dialog.showModal();
    input.focus();
  };
  const render = focus => {
    clearTimeout(timer);
    const kept = document.activeElement?.dataset?.action;
    const top = root.querySelector(".onbScroll")?.scrollTop || 0;
    const step = steps[state.step];
    const last = state.step === steps.length - 1;
    const bar = make("div", "onbBar");
    if (surface === "mac") bar.append(make("span", "lights", make("i"), make("i"), make("i")));
    if (reopened) bar.append(button("닫기", "onbQuiet onbClose", () => leave("설정으로 돌아왔어요."), { id: "close" }));
    const title = make("h1", "", step.title);
    title.tabIndex = -1;
    const logo = document.createElement("img");
    logo.alt = "";
    logo.src = "../../../design/ui/agentflow/icons/web/favicon.svg";
    const progress = make("ol", "onbSteps", ...steps.map((item, index) => {
      const node = button(make("span", "", String(index + 1)), "", () => go(index), { id: `step-${item.id}`, disabled: index > state.step || state.saving });
      node.append(make("em", "", item.name));
      if (index === state.step) node.setAttribute("aria-current", "step");
      if (index < state.step) node.firstChild.replaceChildren(icon("ready"));
      return make("li", "", node);
    }));
    progress.setAttribute("aria-label", "초기 설정 단계");
    const body = { tools: toolsStep, extras: extrasStep, project: projectStep }[step.id]();
    const scroll = make("div", "onbScroll", make("div", "onbColumn",
      make("header", "onbHead", logo, title, make("p", "", step.hint)), progress, ...body));
    const nextLabel = state.saving ? "저장 중…" : !last ? "다음" : state.project ? "시작하기" : "프로젝트 추가";
    const next = button(nextLabel, "primary", () => {
      if (!last) go(state.step + 1);
      else if (state.project) finish();
      else openPicker();
    }, { id: "next", disabled: state.saving || (surface !== "mac" && step.id === "tools" && !readyCount() && !state.statusFailed) });
    const footer = make("footer", "onbFoot",
      state.saveFailed && alertBox("설정을 저장하지 못했어요", "아직 초기 설정 화면이에요. 연결을 확인하고 다시 시도하세요.",
        button("다시 시도", "onbSoft", finish, { id: "retry" })),
      make("div", "onbNav",
        button("이전", "onbQuiet", () => go(state.step - 1), { id: "back", disabled: state.step === 0 || state.saving }),
        make("span", "grow"),
        !reopened && button("건너뛰기", "onbQuiet", () => {
          state.project = "";
          finish();
        }, { id: "skip", disabled: state.saving }),
        next));
    root.replaceChildren(bar, scroll, footer);
    if (focus === "title") title.focus({ preventScroll: true });
    else {
      scroll.scrollTop = top;
      const target = focus === "keep" || focus === "save" ? kept : focus;
      root.querySelector(`[data-action="${target}"]`)?.focus({ preventScroll: true });
      if (focus === "keep") root.querySelector(".onbDetail")?.scrollIntoView({ block: "nearest" });
    }
  };
  addEventListener("keydown", event => {
    if (!root.isConnected) return;
    if (event.key === "Escape" && reopened && !root.querySelector("dialog")) {
      event.preventDefault();
      event.stopImmediatePropagation();
      leave("설정으로 돌아왔어요.");
      return;
    }
    if (event.metaKey || event.ctrlKey) {
      if (["n", "k", ","].includes(event.key.toLowerCase())) event.preventDefault();
      event.stopImmediatePropagation();
    }
  }, true);
  addEventListener("DOMContentLoaded", () => {
    shell = document.getElementById("root");
    hideShell(true);
    document.body.append(root);
    shell.querySelectorAll("dialog:modal").forEach(dialog => {
      dialog.close();
      waiting.add(dialog);
    });
    render("title");
  });
})();
