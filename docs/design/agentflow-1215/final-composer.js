function mountFinalComposer() {
  const root = document.querySelector("#root");
  const style = document.createElement("style");
  style.textContent = `
#root .center.home,#root .dock {max-width:var(--af-composer_max_width)}
#root .dock {container:composer / inline-size;width:calc(100% - 2 * var(--af-s4u));overflow:auto}
#root .idea {padding-inline:var(--af-s4u)!important;box-shadow:inset 0 0 0 1px var(--af-line);border:0;border-radius:var(--af-r_xl);background:var(--af-s1)}
#root .idea>svg:last-child {width:var(--af-icon_lg)!important;height:var(--af-icon_lg)!important;color:var(--af-fg3)}
#root .idea .tile {width:var(--af-avatar_md);height:var(--af-avatar_md);border-radius:var(--af-r_md)}
@media(min-width:761px){#root .idea {min-height:112px;padding-block:var(--af-s4u)}}
@media(max-width:760px){#root .example {border:0;background:none;display:flex;flex-direction:column;gap:var(--af-s2u)}}
#root .af-box {--hit:var(--af-composer_button);background:var(--af-s1);border:1px solid var(--af-line2);border-radius:var(--af-composer_radius);padding:12px 13px 10px;min-height:var(--af-composer_min_height);display:flex;flex-direction:column;gap:var(--af-s2u)}
#root .af-box:focus-within {border-color:var(--af-ring);box-shadow:none}
#root .af-box textarea {width:100%;display:block;min-height:38px;max-height:130px;flex:none;line-height:1.45;padding:1px 2px;font-size:.94rem;color:var(--af-fg)}
#root .af-box textarea::placeholder {color:var(--af-fg4)}
.af-bar {display:flex;align-items:center;gap:var(--af-s1_5u)}
#root .af-bar button {flex:none;min-width:0;min-height:var(--hit);min-width:var(--hit);height:auto;padding:0 var(--af-s2_5u);font-size:.8125rem;white-space:nowrap;gap:var(--af-s1_5u);font-weight:500;border-radius:var(--af-r_md);background:none;border:none;color:var(--af-fg2)}
#root .af-bar button:hover,#root .af-bar button:focus-visible {background:var(--af-s2)}
#root .af-bar svg {width:var(--af-icon_md);height:var(--af-icon_md)}
#root .af-bar .af-file {margin-right:auto;background:var(--af-s2);border:1px solid var(--af-line);width:var(--hit);padding:0;position:relative}
#root .af-file [role="tooltip"] {display:none;position:absolute;left:0;bottom:calc(100% + var(--af-s1u));padding:var(--af-s0_5u) var(--af-s2u);font-size:.75rem;line-height:1.4;background:var(--af-action);color:var(--af-action_ink);border-radius:var(--af-r_sm);pointer-events:none}
#root .af-file:is(:hover,:focus-visible) [role="tooltip"] {display:block}
#root .af-bar .modelToggle {flex:0 1 auto;padding-inline-end:var(--af-s3u)}
#root .af-bar .modelToggle span {min-width:0;overflow:hidden;text-overflow:ellipsis}
#root .af-bar .af-usage {color:var(--af-fg3)}
.af-rule {width:1px;height:var(--af-s4u);background:var(--af-line)}
#root .af-bar .send {height:var(--hit);width:var(--hit);padding:0;background:var(--af-action);color:var(--af-action_ink);border-radius:var(--af-r_lg)}
#root .af-bar .send:disabled {background:var(--af-s3)!important;color:var(--af-fg4)!important}
#root .af-bar .send svg {width:var(--af-icon_lg);height:var(--af-icon_lg)}
#root .af-options {display:none}
@container composer (max-width:556px){
 #root .af-box {--hit:var(--af-composer_compact_button);padding:calc(32px - var(--hit)/2) var(--af-s3u);min-height:112px}
 #root .af-box textarea {font-size:1rem}
 #root .af-bar {gap:1px}
 #root .af-bar button {min-height:var(--hit);padding:0 var(--af-s1_5u)}
 #root .af-bar :is(.send,.af-file) {width:var(--hit);padding:0}
 .af-rule {display:none}
}
@container composer (max-width:336px){
 #root .af-usage span,#root .modelToggle em {display:none}
 #root .af-bar .af-usage {width:40px}
}
@container composer (max-width:283px){
 #root .af-box {padding-inline:var(--af-s1u)}
 #root .af-bar {justify-content:space-between}
 #root .af-bar .af-file {margin-right:0}
 #root .af-bar .modelToggle {width:var(--hit);padding:0!important}
 #root .af-bar .modelToggle>:not(.af-options) {display:none}
 #root .af-options {display:block}
}
.af-panel {position:fixed;inset:auto;margin:0;border-radius:var(--af-r_xl);width:min(var(--af-composer_panel),calc(100vw - 24px));color:var(--af-fg);background:var(--af-s1);box-shadow:0 12px 40px #0003;border:1px solid var(--af-line);font-size:.8125rem;padding:var(--af-s4u);overflow:auto}
.af-panel :is(header,footer,label) {display:flex;flex-wrap:wrap;justify-content:space-between;align-items:center;padding:0;min-height:0;gap:var(--af-s2u);border:none}
.af-panel header strong {font-size:1rem}
.af-panel header span {margin-left:auto;color:var(--af-ring)}
.af-panel button {min-height:var(--af-control_md);padding:0 var(--af-s2u);color:inherit;border:1px solid var(--af-line);border-radius:var(--af-r_md);background:var(--af-s2)}
.af-panel button[aria-label] {padding:0;min-width:var(--af-control_sm);background:none;border:0}
.af-panel progress,.af-panel input {width:100%;margin:var(--af-s2u) 0;accent-color:var(--af-ring)}
.af-panel progress {display:block;height:6px;border-radius:var(--af-r_pill);overflow:hidden;appearance:none}
.af-panel progress::-webkit-progress-bar {background:var(--af-s3)}
.af-panel progress::-webkit-progress-value {background:var(--af-ring)}
.af-panel dl {display:flex;flex-wrap:wrap;justify-content:space-between;padding:0;gap:var(--af-s2u)}
.af-panel dt,.af-panel footer span {color:var(--af-fg3)}
.af-panel dd {font-size:.94rem;margin:0;font-weight:600}
.af-panel select {max-width:100%;font:inherit;color:inherit;background-color:var(--af-s1);border:0}
.af-panel section,.af-panel footer {margin-top:var(--af-s3u);padding-top:var(--af-s3u);border-top:1px solid var(--af-line)}
.af-panel section label {margin-bottom:var(--af-s2u)}
.af-panel .af-more button {width:100%;justify-content:start;margin:var(--af-s1u) 0}
.af-panel button svg {width:var(--af-icon_md)}
@media(max-width:310px){.af-panel dl div {width:100%;display:flex;justify-content:space-between}}
`;
  document.head.append(style);
  const panel = document.createElement("div");
  panel.popover = "auto";
  panel.className = "af-panel";
  panel.id = "composer-popup";
  document.body.append(panel);
  let anchor;
  const place = () => {
    if (!anchor?.isConnected) return panel.hidePopover();
    const box = anchor.closest(".af-box").getBoundingClientRect();
    const maxWidth = Math.min(parseFloat(getComputedStyle(anchor).getPropertyValue("--af-composer_panel")), box.width);
    panel.style.width = maxWidth + "px";
    panel.style.left = box.right - maxWidth + "px";
    panel.style.bottom = innerHeight - box.top + 12 + "px";
    panel.style.maxHeight = Math.max(80, box.top - 24) + "px";
  };
  const open = (button, html) => {
    panel.hidePopover();
    anchor = button;
    panel.innerHTML = html;
    place();
    panel.showPopover();
    panel.querySelector("button,select")?.focus({preventScroll:true});
  };
  const policies = new WeakMap();
  function usage(button) {
    const draft = st();
    const policy = policies.get(draft) || {mode:"custom",index:4,count:1};
    policies.set(draft, policy);
    const levels = [10,25,40,50,75,85];
    open(button, `<header><strong>컨텍스트</strong><span>32% 사용</span><button aria-label="닫기">${ic("X")}</button></header>
      <progress max="100" value="32" aria-label="컨텍스트 사용률"></progress>
      <dl><div><dt>사용한 토큰</dt><dd>64,000</dd></div><div><dt>남은 토큰</dt><dd>136,000</dd></div><div><dt>전체 토큰</dt><dd>200,000</dd></div></dl>
      <section><label>자동 압축<select><option value="default">기본값 따르기</option><option value="provider">모델에 맡기기</option><option value="custom">직접 설정</option></select></label>
      <div><label for="af-threshold">압축 시작 시점<output></output></label><input id="af-threshold" type="range" min="0" max="5" step="1"></div></section>
      <footer><span></span><button>지금 압축</button></footer>`);
    const get = s => panel.querySelector(s);
    get("header button").onclick = () => {panel.hidePopover();button.focus()};
    const mode = get("select"), slider = get("input");
    function update() {
      get("section div").hidden = mode.value !== "custom";
      get("output").value = levels[slider.value] + "%";
      slider.setAttribute("aria-valuetext",get("output").value);
      get("footer span").textContent = "자동 2회 · 수동 " + policy.count + "회";
    }
    mode.value=policy.mode;
    slider.value=policy.index;
    mode.onchange=()=>{policy.mode=mode.value;update()};
    slider.oninput=()=>{policy.index=Number(slider.value);update()};
    get("footer button").onclick=()=>{policy.count++;update()};
    update();
  }
  const observer = new ResizeObserver(([entry]) => {
    const field = entry.target.querySelector("textarea");
    if (!field?.isConnected) return;
    field.placeholder = entry.contentRect.width < 238 ? "메시지 입력…" : "메시지 또는 작업을 입력하세요…";
    resizeComposer();
    if (panel.matches(":popover-open")) place();
  });
  function mount() {
    const box = root.querySelector(".composer");
    if (box?.classList.contains("af-box")) return;
    panel.hidePopover();
    observer.disconnect();
    if (!box) return;
    const field = box.querySelector("textarea"), send = box.querySelector('[data-k="send"]');
    const file = box.querySelector('[data-k="attach"],[data-k="tools"]');
    const model = box.querySelector('[data-k="pickModel"]') || document.createElement("button");
    const active = document.activeElement;
    const extras = [...root.querySelectorAll('.homeTop button,.dock .toPick,.fieldSet button,.type [data-k="mic"]')];
    const destination = extras.find(b=>b.matches(".toPick") && b.textContent.trim());
    if (!field || !file || !send) return;
    if (destination) box.before(destination);
    const overflow = extras.filter(b=>b!==destination);
    const add = document.createElement("button");
    if (!overflow.length) add.dataset.k=file.dataset.k;
    add.className="af-file";
    add.setAttribute("aria-label","추가");
    add.innerHTML = ic("Plus")+'<span role="tooltip">추가</span>';
    if (overflow.length) add.onclick = () => {
      open(add,'<div class="af-more"></div>');
      const menu = panel.querySelector(".af-more");
      for (const command of [file,...overflow]) {
        const item = document.createElement("button");
        item.textContent=command.getAttribute("aria-label")||command.textContent.trim();
        item.onclick=()=>{panel.hidePopover();command.click()};
        menu.append(item);
      }
      menu.firstElementChild.focus();
    };
    const more = document.createElement("div");
    more.hidden=true;
    if (overflow.length) more.append(file,...overflow);
    else file.remove();
    root.querySelector(".homeTop")?.remove();
    box.classList.add("af-box");
    const bar = document.createElement("div");
    bar.className="af-bar";
    const label=model.querySelector("span")?.textContent || "Claude";
    model.className="modelToggle";
    model.innerHTML='<span></span><svg class="af-options" viewBox="0 0 24 24" stroke="currentColor" stroke-width="2" fill="none"><path d="M3 7h3m6 0h9M3 17h9m6 0h3"/><circle cx="9" cy="7" r="3"/><circle cx="15" cy="17" r="3"/></svg>'+ic('ChevronDown');
    const [name,level] = label.split(" · ");
    const shortName = name.startsWith("Default") ? "Claude" : name;
    model.firstChild.textContent=shortName;
    if (level) {
      const effort=document.createElement("em");
      effort.style.fontStyle="normal";
      effort.textContent=" "+level;
      model.firstChild.append(effort);
    }
    if (!model.dataset.k) {
      model.setAttribute("aria-label","모델 선택");
      model.onclick=()=>{
        open(model,'<div class="af-more"><button>Claude</button><button>Codex</button><button>AGY</button></div>');
        panel.querySelectorAll("button").forEach(b=>b.onclick=()=>{model.firstChild.textContent=b.textContent;panel.hidePopover()});
      };
    }
    const ring = document.createElement("button");
    ring.className="af-usage";
    ring.setAttribute("aria-controls",panel.id);
    ring.setAttribute("aria-label","컨텍스트 사용량 32%, 압축 설정");
    ring.innerHTML='<svg viewBox="0 0 20 20" fill="none" stroke-width="2.8"><circle cx="10" cy="10" r="7.6" stroke="var(--af-line2)"/><circle cx="10" cy="10" r="7.6" stroke="var(--af-ring)" pathLength="100" stroke-dasharray="32 68" transform="rotate(-90 10 10)" stroke-linecap="round"/></svg><span>32%</span>';
    ring.onclick=()=>usage(ring);
    send.innerHTML=ic("ArrowUp");
    const rule=document.createElement("span");
    rule.className="af-rule";
    bar.append(add,model,rule,ring,send);
    box.append(field,bar,more);
    box.querySelectorAll(".type,.deskTools").forEach(el => el.remove());
    root.querySelectorAll(".idea>svg:last-child").forEach((arrow,i)=>{
      const chevron=i===2&&!known(st());
      arrow.setAttribute("viewBox","0 0 20 20");
      arrow.innerHTML='<path d="'+(chevron?'M6.5 2.5 14 10l-7.5 7.5':'M3 17 17 3M4 3h13v13')+'"/>';
    });
    if (box.contains(active)) active.focus({preventScroll:true});
    observer.observe(box);
  }
  new MutationObserver(mount).observe(root,{childList:true});
  mount();
}
