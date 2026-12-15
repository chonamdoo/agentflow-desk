function mountComposerCandidates() {
  if (document.getElementById("af-candidates")) return;
  const inputSelector =
    '#prompt,.composer textarea,textarea[aria-label="새 요청"],#pathText,#btext,#draftInput,.ask textarea';
  const menu = document.createElement("div");
  menu.id = "af-candidates";
  menu.setAttribute("role", "listbox");
  menu.hidden = true;
  document.body.append(menu);
  const css = document.createElement("style");
  css.textContent = `
#af-candidates{position:fixed;z-index:9999;overflow:auto;overscroll-behavior:contain;background:var(--af-s1);color:var(--af-fg);box-sizing:border-box;border:var(--af-border_hairline) solid var(--af-line2);border-radius:var(--af-r_lg);padding:var(--af-s1u)}
#af-candidates[hidden]{display:none!important}
#af-candidates:before{content:attr(aria-label);display:block;padding:var(--af-s1_5u) var(--af-s3u);font-size:var(--af-type_ui);font-weight:600;color:var(--af-fg2);border-bottom:var(--af-border_hairline) solid var(--af-line)}
#af-candidates button{width:100%;height:auto;min-height:var(--af-control_lg);display:flex;gap:var(--af-s2_5u);justify-content:start;align-items:center;background:transparent;padding:var(--af-s2u) var(--af-s3u);color:inherit;border:0;border-radius:var(--af-r_md);font:inherit;font-size:var(--af-type_body);text-align:left;white-space:normal;overflow-wrap:anywhere;cursor:pointer}
#af-candidates button[aria-selected=true]{background:var(--af-s3);font-weight:600}
#af-candidates button:before{content:attr(data-prefix);font-weight:600;color:var(--af-fg2);font-size:var(--af-type_title);width:var(--af-icon_md);text-align:center}
#af-candidates button span{margin-inline-start:auto;font-size:var(--af-type_ui);font-weight:400;color:var(--af-fg3)}
`;
  document.head.append(css);
  let field,
    items = [],
    selected = 0,
    start,
    end;
  function close() {
    if (field) {
      field.removeAttribute("aria-activedescendant");
      field.removeAttribute("aria-controls");
    }
    field = null;
    menu.hidden = true;
    menu.replaceChildren();
  }
  function align() {
    if (!field) return;
    if (!field.isConnected || field.disabled || !field.offsetWidth) return close();
    const anchor = field.closest(".box,.composer,.composer-box,.path-scope,.bcompose,.ask") || field;
    const r = anchor.getBoundingClientRect();
    Object.assign(menu.style, {
      left: r.left + "px",
      width: r.width + "px",
      bottom: "calc(" + (innerHeight - r.top) + "px + var(--af-s2u))",
      maxHeight: "min(calc(6 * var(--af-control_lg)), calc(" + r.top + "px - var(--af-s4u)))",
    });
  }
  function select(i) {
    selected = (i + items.length) % items.length;
    const active = menu.children[selected];
    Array.from(menu.children).forEach((b) => b.setAttribute("aria-selected", String(b === active)));
    field.setAttribute("aria-activedescendant", active.id);
    if (selected === 0) menu.scrollTop = 0;
    else if (active.offsetTop < menu.scrollTop) menu.scrollTop = active.offsetTop;
    else if (active.offsetTop + active.offsetHeight > menu.scrollTop + menu.clientHeight)
      menu.scrollTop = active.offsetTop + active.offsetHeight - menu.clientHeight;
  }
  function apply(i) {
    const t = field,
      v = items[i];
    if (!t || !v || t.readOnly || t.disabled) return;
    close();
    t.focus({ preventScroll: true });
    t.setRangeText(v + (/\s/.test(t.value[end] || "") ? "" : " "), start, end, "end");
    t.dispatchEvent(new Event("input", { bubbles: true }));
  }
  function homeChoices(t) {
    const slugs = {
      "딥 드릴": "deep-drill",
      "글 다듬기": "writing-editor",
      "일정 도우미": "schedule-helper",
      "PR 리뷰": "pr-review",
      "UI 디자인": "ui-design",
    };
    if (
      typeof homeBots === "function" &&
      typeof current !== "undefined" &&
      current === "home" &&
      t.closest(".composer")
    )
      return homeBots();
    if (t.dataset.homeBots)
      return t.dataset.homeBots
        .split("|")
        .map((name) => ({ name, slug: slugs[name] }))
        .filter((b) => b.slug);
    if (t.id === "draft" && typeof members !== "undefined")
      return members
        .filter((m) => !m.paused)
        .map((m) => ({ name: m.name, slug: m.slug || slugs[m.name] }))
        .filter((b) => b.slug);
    return null;
  }
  function update(t) {
    if (
      t !== document.activeElement ||
      !t.matches(inputSelector) ||
      t.disabled ||
      t.readOnly ||
      t.selectionStart !== t.selectionEnd
    )
      return close();
    const prefix = t.value.slice(0, t.selectionStart).match(/(?:^|\s)([@/])([^\s@/]*)$/);
    if (!prefix) return close();
    const symbol = prefix[1],
      q = prefix[2].toLowerCase();
    const projectFiles = t.closest(".composer.deskBox,.phone .composer") && typeof samples !== "undefined";
    const sources = t.dataset.audience
      ? [t.dataset.audience.split("|"), ["PR 리뷰 체크리스트", "버그 조사", "UI 디자인", "일정 정리"]]
      : t.id === "prompt"
        ? [
            ["신청 검토", "딥 드릴"],
            ["리뷰", "요약"],
          ]
        : projectFiles
          ? [
              ["README.md", "package.json"],
              ["write-for-work", "code-review"],
            ]
          : [
              typeof members !== "undefined"
                ? members
                    .map((m) => m.name)
                    .concat(typeof projectList === "function" ? projectList() : [])
                : ["딥 드릴", "PR 리뷰", "UI 디자인"],
              ["PR 리뷰 체크리스트", "버그 조사", "UI 디자인", "일정 정리"],
            ];
    const bots = symbol === "@" ? homeChoices(t) : null;
    const namesBySlug = new Map(
      bots
        ?.filter((b) => (b.name + " " + b.slug).toLowerCase().includes(q))
        .map((b) => ["@" + b.slug, b.name]),
    );
    items = bots
      ? [...namesBySlug.keys()]
      : sources[symbol === "@" ? 0 : 1]
          .filter((v) => v.toLowerCase().includes(q))
          .map((v) => symbol + v);
    if (!items.length) return close();
    field = t;
    end = t.selectionStart;
    start = end - prefix[2].length - 1;
    const category = symbol === "/"
      ? "명령어 및 스킬"
      : bots
        ? "봇"
        : projectFiles && !t.dataset.audience && t.id !== "prompt"
          ? "파일"
          : "멘션";
    menu.setAttribute("aria-label", category);
    t.setAttribute("aria-controls", menu.id);
    menu.replaceChildren(
      ...items.map((v, i) => {
        const b = document.createElement("button");
        b.type = "button";
        b.id = "af-candidate-" + i;
        b.tabIndex = -1;
        b.dataset.prefix = symbol;
        b.textContent = v.slice(1);
        const name = namesBySlug.get(v);
        if (name) {
          b.textContent = name;
          const slug = document.createElement("span");
          slug.textContent = v;
          b.append(slug);
        }
        b.setAttribute("role", "option");
        b.setAttribute("aria-label", name ? name + " " + v : v);
        b.onmousedown = (e) => e.preventDefault();
        b.onmousemove = () => select(i);
        b.onclick = () => apply(i);
        return b;
      }),
    );
    menu.hidden = false;
    align();
    if (field) select(0);
  }
  document.addEventListener("input", (e) => {
    if (!e.isComposing) update(e.target);
  });
  document.addEventListener("compositionend", (e) => update(e.target));
  window.addEventListener(
    "pointerdown",
    (e) => {
      if (field && !menu.contains(e.target)) close();
    },
    true,
  );
  document.addEventListener("focusout", (e) => {
    if (e.target === field && !menu.contains(e.relatedTarget)) close();
  });
  function checkSelection() {
    if (field && (field.selectionStart !== end || field.selectionEnd !== end)) close();
  }
  document.addEventListener("selectionchange", checkSelection);
  document.addEventListener("select", checkSelection, true);
  document.addEventListener("focusin", (e) => {
    if (e.target !== field && !menu.contains(e.target)) close();
  });
  document.addEventListener(
    "keydown",
    (e) => {
      if (!field || field !== e.target || e.isComposing || e.keyCode === 229) return;
      if (["ArrowLeft", "ArrowRight", "Home", "End", "Tab"].includes(e.key)) return close();
      if (!["ArrowUp", "ArrowDown", "Enter", "Escape"].includes(e.key)) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      if (e.key === "Escape" || e.shiftKey) return close();
      if (e.key === "Enter") return apply(selected);
      select(selected + (e.key === "ArrowUp" ? -1 : 1));
    },
    true,
  );
  window.addEventListener("resize", align);
  window.addEventListener("scroll", align, true);
  new MutationObserver(() => {
    if (field && !field.isConnected) close();
  }).observe(document.body, { childList: true, subtree: true });
}
