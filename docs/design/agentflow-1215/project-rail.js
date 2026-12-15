function mountProjectRail(openProject) {
  const style = document.createElement("style")
  style.textContent = `
    [data-project-heading], [data-project-row] {
      --rail-action: var(--af-s7u);
      --rail-icon: var(--af-icon_md);
      --rail-inset: var(--af-s2_5u);
      box-sizing: border-box;
      width: 100%;
      min-width: 0;
    }
    @media (pointer: coarse), (max-width: 760px) {
      [data-project-heading], [data-project-row] { --rail-action: var(--af-control_lg); }
    }
    :is(#view .rail .rail-scroll,body) [data-project-heading] {
      display: grid;
      grid-template-columns: minmax(0,1fr) var(--rail-action);
      align-items: center;
      padding: 0 0 0 var(--rail-inset);
      min-height: var(--rail-action);
      font-size: var(--af-type_ui);
      color: var(--af-fg3);
      height: auto;
      margin: var(--af-s3_5u) 0 var(--af-s1u);
      gap: var(--af-s1u);
      line-height: 1.4;
    }
    :is(#view .rail .rail-scroll,body) [data-project-heading] > button,
    :is(#view .rail .rail-scroll,body) [data-project-row] > button:not([data-project-name]) {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      width: var(--rail-action);
      min-width: 0;
      min-height: var(--rail-action);
      height: var(--rail-action);
      margin: 0;
      padding: 0;
      opacity: 1;
      box-sizing: border-box;
    }
    :is(#view .rail .rail-scroll,body) [data-project-heading] > button {
      color: inherit;
      background: transparent;
      border: none;
      border-radius: var(--af-r_md);
      cursor: pointer;
    }
    :is(#view .rail .rail-scroll,body) [data-project-heading] > button:hover {
      background: color-mix(in srgb, currentColor 10%, transparent);
    }
    :is(#view .rail .rail-scroll,body) [data-project-heading] > button svg {
      width: var(--rail-icon);
      height: var(--rail-icon);
      pointer-events: none;
    }
    :is(#view .rail .rail-scroll,body) [data-project-row]:not([hidden]):not(:has(.filtered,[hidden].project)) {
      display: grid;
      align-items: center;
      grid-template-columns: var(--rail-action) minmax(0,1fr) repeat(2,var(--rail-action));
      gap: 0;
      padding: 0;
    }
    :is(#view .rail .rail-scroll,body) [data-project-row] > [data-project-name] {
      display: flex;
      text-align: start;
      min-width: 0;
      width: 100%;
      padding-inline: 0 var(--af-s1u);
      justify-content: flex-start;
    }
    :is(#view .rail .rail-scroll,body) [data-project-row]:is(.selected,:has(.selected)) {
      background: var(--af-s3);
      color: var(--af-fg);
      box-shadow: none;
      border-color: transparent;
    }
    :is(#view .rail .rail-scroll,body) [data-project-row] > [data-project-name].selected {
      border-color: transparent;
      background: transparent;
      box-shadow: none;
    }
    :is(#view .rail .rail-scroll,body) [data-project-row]:is(.selected,:has(.selected)) [data-project-name] { color: var(--af-fg); }
    [data-project-row] button:focus-visible {
      outline: var(--af-border_thick) solid currentColor;
      outline-offset: calc(-1 * var(--af-border_thick));
    }
    [data-project-name] > svg { flex-shrink: 0; }
    [data-project-name] > span {
      min-width: 0;
      white-space: nowrap;
      overflow: hidden;
      text-overflow: ellipsis;
    }
  `
  document.head.append(style)
  function heading(node) {
    const title = node.firstChild?.textContent.trim()
    if (!/^프로젝트(?:$|\s*·)/.test(title)) return
    let add = node.querySelector("button")
    if (!add) {
      add = document.createElement("button")
      add.type = "button"
      add.addEventListener("click", openProject)
    }
    add.title = "프로젝트 추가"
    add.setAttribute("aria-label", add.title)
    add.innerHTML = '<svg aria-hidden="true" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><path d="M2 8h12M8 2v12"/></svg>'
    const label = document.createElement("span")
    label.textContent = title
    node.dataset.projectHeading = ""
    node.replaceChildren(label, add)
  }
  function projectRow(row) {
    const name = row.querySelector(":scope > .folderName, :scope > .project")
    if (!name || row.children.length !== 4) return
    row.dataset.projectRow = ""
    name.dataset.projectName = ""
    if (!name.title) name.title = name.textContent.trim()
  }
  function render() {
    document.querySelectorAll(":is(aside .lab,.rail .cap,.rail-cap,.scrollname,[data-project-section]):not([data-project-heading])").forEach(heading)
    document.querySelectorAll(":is(aside .folderLine,.rail .tree):not([data-project-row])").forEach(projectRow)
  }
  render()
  new MutationObserver(render).observe(document.body, {childList:true,subtree:true})
}
