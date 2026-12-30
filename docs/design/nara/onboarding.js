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
  const { button, mark, steps: progress, item, list, empty, command, row, note, page } = NaraParts;
  const tones = { ready: "checked", login: "warning", broken: "failed", checking: "busy" };
  const root = document.createElement("div");
  root.className = "npg";
  root.dataset.cover = "";
  if (surface === "phone") root.dataset.touch = "";
  root.dataset.testid = "onboarding";
  root.setAttribute("role", "main");
  root.setAttribute("aria-label", "초기 설정");
  const live = document.createElement("p");
  live.className = "nlive";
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
  const say = text => {
    state.note = text;
    render("keep");
  };
  const act = (id, label, options = {}) => button({ label, ...options, data: { "data-action": id, ...options.data } });
  const toolRow = id => {
    const status = state.checks[id];
    const tool = tools[id];
    const expanded = state.open === id;
    const action = actions[status];
    const more = expanded && [
      status === "broken" ? "<p>파일은 있지만 실행되지 않아요. 다시 설치하거나 남은 파일을 직접 지우세요. 앱은 이 파일을 바꾸지 않아요.</p><code>[끊긴 링크] /opt/homebrew/bin/grok — 없는 파일을 가리킵니다 (/opt/homebrew/lib/node_modules/grok/cli.js)</code>" : "",
      command(status === "login" ? tool.login : tool.install, [
        act("copy", "명령 복사", { kind: "tonal", size: "line" }),
        act("terminal", "터미널에서 열기", { kind: "tonal", size: "line" }),
      ]),
    ].join("");
    return item({
      lead: mark(tones[status] || "empty"),
      title: tool.name,
      sub: status === "ready" ? "준비됨 · 개인 계정" : labels[status],
      tone: { login: "warning", broken: "failed" }[status],
      action: action && act(`tool-${id}`, action, { kind: "tonal", size: "line", trailing: "r", expanded, name: `${tool.name} ${action}` }),
      more,
      data: { "data-state": status, "data-tool": id },
    });
  };
  const toolsStep = () => {
    const ids = Object.keys(tools).sort((a, b) => order.indexOf(state.checks[a]) - order.indexOf(state.checks[b]));
    const checking = Object.values(state.checks).includes("checking");
    const summary = checking ? "설치와 로그인 상태를 확인하고 있어요."
      : state.statusFailed ? "아래 도구의 상태를 아직 몰라요."
        : readyCount() ? `준비된 도구 ${readyCount()}개`
          : "준비된 도구가 없어요. 건너뛰고 나중에 연결해도 돼요.";
    return [
      state.statusFailed ? note({ kind: "bad", title: "도구 상태를 확인하지 못했어요", sub: "서버 연결을 확인한 뒤 다시 확인을 누르세요." }) : "",
      list(ids.map(toolRow)),
      `<div class="nsm"><span>${state.note || summary}</span>${act("recheck", "다시 확인", { kind: "text", size: "page", disabled: checking })}</div>`,
    ].join("");
  };
  const extrasStep = () => {
    const icon = name => `<i class="ld">${NaraIcons.icon(name, 20)}</i>`;
    const toggle = (key, name) => `<button type="button" class="switch" role="switch" aria-checked="${state[key]}" aria-label="${name}" data-action="${key}"><i></i></button>`;
    return list([
      item({ lead: icon("mic"), title: "음성 받아쓰기", sub: "이 브라우저에서 쓸 수 있어요", tone: "good", action: "<small>사용 가능</small>" }),
      item({ lead: icon("say"), title: "답변 읽어 주기", sub: "다른 탭에 있을 때 끝난 답변을 읽어요", action: toggle("readAloud", "답변 읽어 주기") }),
      item({ lead: icon("bell"), title: "브라우저 알림", sub: "답이 필요하거나 작업이 끝나면 알려요", action: toggle("notify", "브라우저 알림") }),
    ]);
  };
  const projectStep = () => state.project
    ? list([item({ lead: mark("checked"), title: state.project, sub: `~/Projects/${state.project}`, data: { "data-state": "ready" } })])
    : empty({ ic: "folder", title: "아직 프로젝트가 없어요", sub: "폴더를 고르거나, 저장소 주소를 넣거나, 이름만 정해 새로 만들 수 있어요." });
  const openPicker = () => {
    const dialog = document.createElement("dialog");
    dialog.className = "other";
    dialog.setAttribute("aria-label", "프로젝트 추가");
    dialog.innerHTML = `<div class="inside"><div class="modalhead"><h2>프로젝트 추가</h2><span class="grow"></span><button type="button" class="icon" aria-label="닫기" data-action="cancel">${NaraIcons.icon("x", 18)}</button></div><div class="otherbody"><input aria-label="프로젝트 이름" placeholder="예: 우리 동네 지도">${row([
      act("folder", "폴더 선택", { kind: "tonal", size: "page" }), act("clone", "저장소 가져오기", { kind: "tonal", size: "page" }),
      `<span class="grow"></span>`, act("cancel", "취소", { kind: "text", size: "page" }), act("create", "새로 만들기", { kind: "primary", size: "page", disabled: true }),
    ])}</div></div>`;
    const input = dialog.querySelector("input");
    input.addEventListener("input", () => { dialog.querySelector("[data-action=create]").disabled = !input.value.trim(); });
    input.addEventListener("keydown", event => {
      if (event.key === "Enter" && !event.isComposing && input.value.trim()) add(input.value.trim());
    });
    dialog.addEventListener("close", () => {
      dialog.remove();
      root.querySelector("[data-action=next]")?.focus();
    });
    root.append(dialog);
    dialog.showModal();
    input.focus();
  };
  const add = name => {
    state.project = name;
    root.querySelector("dialog").close();
    finish();
  };
  const last = () => state.step === steps.length - 1;
  const handlers = {
    back: () => go(state.step - 1),
    next: () => !last() ? go(state.step + 1) : state.project ? finish() : openPicker(),
    skip: finish,
    retry: finish,
    recheck,
    close: () => leave("설정으로 돌아왔어요."),
    copy: () => say("명령을 복사했어요."),
    terminal: () => say("터미널을 열었어요. 끝나면 다시 확인을 누르세요."),
    cancel: () => root.querySelector("dialog").close(),
    create: () => add(root.querySelector("dialog input").value.trim()),
    folder: () => add("agentflow-desk"),
    clone: () => add("nara-mobile"),
  };
  root.addEventListener("click", event => {
    const id = event.target.closest("[data-action]")?.dataset.action;
    if (!id) return;
    if (handlers[id]) handlers[id]();
    else if (id.startsWith("step-")) go(steps.findIndex(step => step.id === id.slice(5)));
    else if (id.startsWith("tool-")) {
      state.open = state.open === id.slice(5) ? "" : id.slice(5);
      render("keep");
    } else {
      state[id] = !state[id];
      render("keep");
    }
  });
  const render = focus => {
    clearTimeout(timer);
    const kept = document.activeElement?.dataset?.action;
    const top = root.querySelector(".npgs")?.scrollTop || 0;
    const step = steps[state.step];
    const nextLabel = state.saving ? "저장 중…" : !last() ? "다음" : state.project ? "시작하기" : "프로젝트 추가";
    root.innerHTML = page({
      bar: [surface === "mac" ? `<span class="lights"><i></i><i></i><i></i></span>` : reopened ? "<span></span>" : "", reopened ? act("close", "닫기", { kind: "text", size: "page" }) : ""].join(""),
      logo: "../../../design/ui/agentflow/icons/web/favicon.svg",
      title: step.title,
      sub: step.hint,
      progress: progress(steps, state.step, { label: "초기 설정 단계", pick: item => ({ "data-action": `step-${item.id}`, disabled: state.saving || steps.indexOf(item) > state.step }) }),
      body: { tools: toolsStep, extras: extrasStep, project: projectStep }[step.id](),
      notice: state.saveFailed ? note({ kind: "bad", title: "설정을 저장하지 못했어요", sub: "아직 초기 설정 화면이에요. 연결을 확인하고 다시 시도하세요.", action: act("retry", "다시 시도", { kind: "tonal", size: "line" }) }) : "",
      start: act("back", "이전", { kind: "text", size: "page", disabled: state.step === 0 || state.saving }),
      end: [reopened ? "" : act("skip", "건너뛰기", { kind: "text", size: "page", disabled: state.saving }),
        act("next", nextLabel, { kind: "primary", size: "page", disabled: state.saving || (surface !== "mac" && step.id === "tools" && !readyCount() && !state.statusFailed) })].join(""),
    });
    if (focus === "title") root.querySelector("h1").focus({ preventScroll: true });
    else {
      root.querySelector(".npgs").scrollTop = top;
      const target = focus === "keep" || focus === "save" ? kept : focus;
      root.querySelector(`[data-action="${target}"]`)?.focus({ preventScroll: true });
      if (focus === "keep") root.querySelector(".nitm")?.scrollIntoView({ block: "nearest" });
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
