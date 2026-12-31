(() => {
  const params = new URLSearchParams(window.naraParams || "");
  if (params.get("accountBadge") !== "1") return;
  const phone = params.get("phone");
  const icon = (key, size = 16) => NaraIcons.paths[key] ? NaraIcons.icon(key, size) : "";
  const html = value => String(value ?? "").replace(/[&<>"]/g, c => ({ "&":"&amp;", "<":"&lt;", ">":"&gt;", '"':"&quot;" })[c]);
  const names = NaraAccountName;
  const providers = [
    { id: "codex", name: "Codex", models: ["GPT-6.3 Astra", "GPT-6.3", "GPT-6.2 Mini"] },
    { id: "claude", name: "Claude", models: ["Opus 5.6", "Sonnet 5.6", "Haiku 5.6"] },
    { id: "agy", name: "Antigravity", models: ["Gemini Neon", "Gemini Carbon", "Gemini Helium"] }
  ];
  const provider = id => providers.find(p => p.id === id);
  const address = (p, id) => p + "/" + id;
  const HOST_LABEL = "서버 기본 로그인";
  const cases = {
    multi:"여러 계정",
    single:"한 계정",
    collision:"이름 겹침",
    unknown:"미확인",
    host:"서버 기본 로그인",
    hostLegacy:"서버 기본(이전 버전)",
    hostSingle:"서버 기본만"
  };
  const initial = Object.hasOwn(cases, params.get("acctCase")) ? params.get("acctCase") : "multi";
  const sample = (p, idx, alias, balance) => ({ id:p.slice(0, 2) + "-" + idx, alias, balance });
  const byId = key => document.querySelector('[data-testid="nara-acct-' + key + '"]');
  const focus = key => byId(key)?.focus({ preventScroll:true });
  let active, accounts, scenario, draft, root, newAccount, previous, timer;

  function reset(key) {
    scenario = key;
    const clash = key === "collision";
    accounts = {
      codex: [sample("codex",1,clash ? "업무-모바일개발팀" : "기본","5시간 72% 남음"),
              sample("codex",2,clash ? "업무-결제정산팀" : "업무","주간 48% 남음")],
      claude: [sample("claude",1,"기본","5시간 86% 남음"), sample("claude",2,"Eddie","주간 32% 남음")],
      agy: [sample("agy",1,"연구","오늘 61% 남음")]
    };
    if (key === "single" || key === "host" || key === "hostLegacy") {
      for (const p of providers) accounts[p.id].length = 1;
    } else if (key === "hostSingle") {
      for (const p of providers) accounts[p.id].length = 0;
    }
    const p = provider(params.get("acctProvider")) || providers[0];
    const a = accounts[p.id];
    const isHostCase = key === "host" || key === "hostLegacy" || key === "hostSingle";
    active = {
      p:p.id,
      model:p.models[0],
      id:key === "unknown" ? null : key === "hostLegacy" ? "default:" + p.id : isHostCase ? null : a[key === "multi" && a.length > 1 ? 1 : 0].id,
      hostLoginInUse:isHostCase && key !== "hostLegacy"
    };
  }
  const choices = p => names.badges(accounts[p]);
  const selected = s => choices(s.p).find(a => a.id === s.id);
  const sessionKind = s => {
    if (selected(s)) return "registered";
    if (s.id === "default:" + s.p || (s.id == null && s.hostLoginInUse === true)) return "host";
    return "unknown";
  };
  const showName = p => accounts[p].length > 1 || (p === active.p && sessionKind(active) === "host");
  const hasProviderRegistered = p => accounts[p].length > 0;
  const singleLayout = () => {
    if (sessionKind(active) === "host") return !hasProviderRegistered(active.p);
    return providers.every(item => accounts[item.id].length <= 1) && !!selected(active);
  };
  const accountLabel = s => {
    const kind = sessionKind(s);
    if (kind === "host") return hasProviderRegistered(s.p) ? HOST_LABEL : "";
    if (kind === "unknown") return "계정 미확인";
    return showName(s.p) ? selected(s).alias : "";
  };
  const label = s => {
    const name = accountLabel(s);
    return name ? s.model + " · " + name : s.model;
  };
  const summary = s => provider(s.p).name + " · " + label(s);
  const badgeIcon = (p, a, key, kind) => {
    const index = providers.findIndex(option => option.id === p);
    const src = typeof FD !== "undefined" ? FD[index] : null;
    const badgeKind = !kind || kind === "registered" ? (a ? "multi" : "unknown") : kind;
    const badge = badgeKind === "host" ? "@" : badgeKind === "unknown" ? "?" : badgeKind === "single" ? "" : (a?.badge || "");
    return `<span class="naraAcctIconWrap" aria-hidden="true">
      ${src ? `<img class="naraAcctProviderImg" src="${html(src)}" alt="">` : html(provider(p).name[0])}
      ${badge ? `<span class="naraAcctCornerBadge" data-testid="nara-acct-${key}" data-badge-kind="${badgeKind}">${html(badge)}</span>` : ""}
    </span>`;
  };

  function syncComposer() {
    const box = document.querySelector('[data-part="input"]:not(.voiceComposer)');
    if (!box) return;
    const handheld = box.classList.contains("phonewrite");
    const line = handheld ? box : box.querySelector(".line");
    if (!line) return;
    const original = line.querySelector("button.model:not(.naraAcctTrigger)");
    const single = singleLayout();
    const activeKind = sessionKind(active);
    const triggerBadgeKind = single ? "single" : activeKind;
    if (original) {
      original.hidden = !single;
      if (single) {
        const model = original.querySelector(".smallhide.cut");
        if (model) model.textContent = " · " + active.model;
        original.setAttribute("aria-haspopup", "dialog");
        original.setAttribute("aria-expanded", String(!!root && !newAccount));
        original.title = "모델 선택 · " + summary(active);
        original.setAttribute("aria-label", original.title);
      }
      original.toggleAttribute("data-nara-acct-orig", !single);
      if (!original.dataset.naraBound) {
        original.dataset.naraBound = "1";
        original.addEventListener("click", event => {
          event.stopPropagation();
          open(false, original);
        });
      }
    }
    let button = byId("trigger");
    if (!button || !line.contains(button)) {
      button = document.createElement("button");
      button.type = "button";
      button.className = "model naraAcctTrigger" + (handheld ? " naraAcctTriggerPhone" : "");
      button.dataset.testid = "nara-acct-trigger";
      button.setAttribute("aria-haspopup", "dialog");
      button.onclick = () => open(false, button);
      if (handheld) line.querySelector("textarea").after(button);
      else if (original) original.after(button);
      else line.querySelector(".grow")?.after(button);
    }
    button.hidden = single;
    button.classList.toggle("isAndroid", phone === "android");
    button.setAttribute("aria-expanded", String(!!root && !newAccount));
    button.title = "모델과 계정 선택 · " + summary(active);
    button.setAttribute("aria-label", button.title);
    button.innerHTML = badgeIcon(active.p, selected(active), "corner-badge", triggerBadgeKind) +
      `<span class="naraAcctTriggerLabel" data-testid="nara-acct-trigger-label">${html(label(active))}</span>` +
      (handheld ? "" : icon("d", 14));
    let controls = byId("demo-bar");
    if (!controls) {
      const host = document.querySelector(".historyLog, .scroll, .phonebody") || box.closest(".compose") || box;
      controls = document.createElement("div");
      controls.dataset.testid = "nara-acct-demo-bar";
      controls.className = "naraAcctDemoBar";
      controls.innerHTML = `<select aria-label="시안 상태">${Object.entries(cases).map(([id,text]) =>
        `<option value="${id}" data-testid="nara-acct-case-${id}">${text}</option>`).join("")}</select>
        <button type="button" data-testid="nara-acct-pick">모델 선택</button>
        <button type="button" class="naraAcctDemoBtn" data-testid="nara-acct-add">${icon("plus")}계정 추가</button>`;
      controls.querySelector("select").onchange = e => { reset(e.target.value); syncComposer(); };
      controls.querySelector('[data-testid="nara-acct-add"]').onclick = e => open(true, e.currentTarget);
      controls.querySelector('[data-testid="nara-acct-pick"]').onclick = e => open(false, e.currentTarget);
      host.before(controls);
    }
    const pick = byId("pick");
    pick.hidden = !single || !handheld;
    pick.title = "모델 선택 · " + summary(active);
    pick.setAttribute("aria-label", pick.title);
    pick.setAttribute("aria-haspopup","dialog");
    pick.setAttribute("aria-expanded",String(!!root && !newAccount));
    controls.querySelector("select").value = scenario;
    if (root && !previous?.isConnected) previous = openerFor(newAccount);
  }

  function openerFor(adding) {
    if (adding) return byId("add");
    const trigger = byId("trigger");
    if (!trigger?.hidden) return trigger;
    return document.querySelector('[data-part="input"] button.model:not(.naraAcctTrigger)') || byId("pick");
  }

  function close(message) {
    root?.close();
    root?.remove();
    root = draft = null;
    syncComposer();
    const target = previous?.isConnected && !previous.hidden ? previous : openerFor(newAccount);
    target?.focus({ preventScroll:true });
    if (message) {
      const toast = document.createElement("div");
      toast.className = "naraAcctToast";
      toast.dataset.testid = "nara-acct-toast";
      toast.setAttribute("role","status");
      toast.textContent = message;
      document.body.append(toast);
      clearTimeout(timer);
      timer = setTimeout(() => toast.remove(), 2000);
    }
  }

  function open(adding, opener) {
    if (root) return;
    byId("toast")?.remove();
    previous = opener;
    newAccount = adding;
    draft = { ...active, query:"" };
    root = document.createElement("dialog");
    root.className = "naraAcctBackdrop" + (phone ? " isPhone" : "") + (phone === "android" ? " isAndroid" : "");
    root.dataset.testid = "nara-acct-backdrop";
    root.setAttribute("aria-labelledby","account-dialog-title");
    root.oncancel = event => { event.preventDefault(); close(); };
    root.onclick = event => { if (event.target === root) close(); };
    document.body.append(root);
    render();
    root.showModal();
    syncComposer();
    focus(adding ? "name" : "dialog");
  }

  function render() {
    const p = provider(draft.p);
    const chosen = selected(draft);
    const current = selected(active);
    const dirty = sessionKind(draft) !== "unknown" && (active.p !== draft.p || active.id !== draft.id || active.model !== draft.model);
    const title = newAccount ? "계정 추가" : "모델과 계정 선택";
    root.innerHTML = `<div class="naraAcctDialog" tabindex="-1" data-testid="nara-acct-dialog">
      ${phone ? '<div class="naraAcctGrab" aria-hidden="true"></div>' : ""}
      <div class="naraAcctHead"><h2 id="account-dialog-title">${title}</h2>
        <button type="button" class="naraAcctClose" data-testid="nara-acct-close" aria-label="닫기">${icon("x",18)}</button>
      </div>
      ${newAccount ? addForm(p) : picker(p, current, chosen, dirty)}
      <div class="naraAcctFoot">
        <button type="button" class="naraAcctBtnCancel" data-testid="nara-acct-cancel">취소</button>
        <button type="button" class="naraAcctBtnApply" data-testid="nara-acct-apply" ${newAccount || !dirty ? "disabled":""}>${newAccount ? "추가" : "적용"}</button>
      </div></div>`;
    byId("close").onclick = byId("cancel").onclick = () => close();
    if (newAccount) return connectForm();
    byId("apply").onclick = () => {
      if (!dirty) return;
      active = { p:draft.p, id:draft.id, model:draft.model, hostLoginInUse:draft.hostLoginInUse };
      close(label(active) + " 선택됨");
    };
    root.querySelectorAll("[data-key]").forEach(button => {
      button.onclick = () => {
        const [id, key] = button.dataset.key.split("/");
        const same = id === draft.p;
        draft = { p:id, id:key, model:same ? draft.model : provider(id).models[0], query:"" };
        const target = button.dataset.testid;
        render();
        root.querySelector('[data-testid="' + target + '"]')?.focus();
      };
    });
    const search = byId("search");
    search.oninput = () => {
      draft.query = search.value;
      renderModels();
    };
    renderModels();
  }

  function picker(p, current, chosen, dirty) {
    const rail = providers.flatMap(item => choices(item.id).map(a => {
      const on = item.id === p.id && a.id === draft.id;
      const title = item.name + (showName(item.id) ? " · " + a.alias : "");
      return `<button type="button" class="naraAcctRailBtn" data-key="${address(item.id,a.id)}"
        data-testid="nara-acct-rail-${item.id}-${a.id}" title="${html(title)}" aria-label="${html(title)}" aria-pressed="${on}">
        ${badgeIcon(item.id, a, "row-badge-" + a.id)}<span class="naraAcctRailText">${html(showName(item.id) ? a.alias : item.name)}</span>
      </button>`;
    })).join("");
    const activeKind = sessionKind(active);
    const draftKind = sessionKind(draft);
    const activeBadgeKind = singleLayout() ? "single" : activeKind;
    const heading = accountLabel(draft);
    const notice = draftKind === "host" && hasProviderRegistered(draft.p)
      ? '<div class="naraAcctNotice" data-testid="nara-acct-host-notice" role="status">서버 기본 로그인으로 대화 중이에요. 프로젝트 기본 계정과는 별개예요.</div>'
      : draftKind === "unknown"
        ? '<div class="naraAcctNotice" data-testid="nara-acct-unknown-notice" data-tone="warn" role="status">계정을 확인할 수 없어요. 사용할 계정을 골라 주세요.</div>'
        : "";
    return `<div class="naraAcctSummaryStrip">
        <div class="naraAcctSummaryRow" data-testid="nara-acct-current-summary">
          <strong>사용 중</strong>${badgeIcon(active.p,current,"active",activeBadgeKind)}
          <span class="naraAcctSummaryText">${html(summary(active))}</span></div>
      </div>
      <div class="naraAcctBody">
        <div class="naraAcctRail" role="group" aria-label="제공자와 계정">${rail || '<div class="naraAcctNotice" data-testid="nara-acct-empty-rail">등록된 계정이 없어요.</div>'}</div>
        <div class="naraAcctCol">
          <div class="naraAcctColHead" aria-live="polite">${html(p.name)}${heading ? " · " + html(heading) : ""}</div>
          ${notice}
          <label class="naraAcctSearchWrap">${icon("search",15)}<input type="search" data-testid="nara-acct-search" placeholder="모델 검색" aria-label="모델 검색" autocomplete="off" value="${html(draft.query)}"></label>
          <div class="naraAcctList" role="group" aria-label="모델 목록"></div>
          ${chosen ? `<div class="naraAcctBalance">${html(chosen.balance)}</div>` : ""}
        </div>
      </div>
      <div class="naraAcctPending" data-testid="nara-acct-preview-status" role="status">${dirty ? (draft.added ? "계정을 추가했어요. " : "") + "적용할 선택 · " + html(summary(draft)) : ""}</div>`;
  }

  function renderModels() {
    const p = provider(draft.p);
    const list = root.querySelector(".naraAcctList");
    list.replaceChildren();
    p.models.forEach((model,index) => {
      if (!model.toLowerCase().includes(draft.query.trim().toLowerCase())) return;
      const on = model === draft.model;
      const button = document.createElement("button");
      button.className = "naraAcctRow";
      button.type = "button";
      button.dataset.testid = "nara-acct-model-" + p.id + "-" + index;
      button.setAttribute("aria-pressed",String(on));
      button.innerHTML = `<span>${html(model)}</span>${on ? icon("ok",17) : ""}`;
      button.onclick = () => {
        draft.model = model;
        const value = button.dataset.testid;
        render();
        root.querySelector('[data-testid="' + value + '"]')?.focus();
      };
      list.append(button);
    });
    if (!list.childElementCount) list.textContent = "일치하는 모델이 없어요.";
  }

  function addForm(p) {
    return `<form class="naraAcctForm" data-part="form">
      <label>서비스<select data-testid="nara-acct-service">${providers.map(item =>
        `<option value="${item.id}" ${item.id === p.id ? "selected":""}>${html(item.name)}</option>`).join("")}</select></label>
      <label>계정 이름 (필수)<input type="text" data-testid="nara-acct-name" required autocomplete="off" placeholder="예) 업무용" aria-describedby="account-hint"></label>
      <div id="account-hint" role="status"></div>
    </form>`;
  }

  function connectForm() {
    const input = byId("name"), select = byId("service"), submit = byId("apply");
    const validate = () => {
      const result = names.validate(input.value,accounts[select.value].map(a => a.alias));
      submit.disabled = !result.ok;
      input.setAttribute("aria-invalid", String(!!input.value && !result.ok));
      root.querySelector("#account-hint").textContent = result.ok
        ? accounts[select.value].length ? "아이콘에 표시할 글자 · " + names.badges([...accounts[select.value], sample(select.value, accounts[select.value].length + 1, result.name)]).at(-1).badge : "이 이름을 사용할 수 있어요."
        : input.value ? result.msg : "이 계정을 구분할 이름을 14자 이내로 입력해 주세요.";
      return result;
    };
    let composing = false;
    input.oncompositionstart = () => { composing = true; submit.disabled = true; };
    input.oncompositionend = () => { composing = false; validate(); };
    input.oninput = () => { if (!composing) validate(); };
    select.onchange = validate;
    validate();
    const save = () => {
      if (composing) return;
      const result = validate();
      if (!result.ok) return;
      const p = select.value;
      const a = sample(p,accounts[p].length + 1,result.name,"사용량 미확인");
      accounts[p].push(a);
      close();
      open(false,openerFor(false));
      draft = { p, id:a.id, model:p === active.p ? active.model : provider(p).models[0], query:"", added:true };
      render();
      focus("rail-" + p + "-" + a.id);
    };
    input.form.onsubmit = e => { e.preventDefault(); if (!composing) save(); };
    submit.onclick = save;
  }

  reset(initial);
  const observer = new MutationObserver(() => {
    if ((!byId("trigger") || !byId("demo-bar")) && document.querySelector('.phonewrite textarea, .compose .line > button.model')) syncComposer();
  });
  observer.observe(document.body, { childList:true, subtree:true });
  syncComposer();
  if (params.get("acctOpen") === "1") open(false,openerFor(false));
  if (params.get("acctOpen") === "add") open(true,openerFor(true));
})();
