function afVariables(tokens) {
  const chevron = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 14 14"><path d="M2 5l5 5 5-5" fill="none" stroke="${tokens.fg2}" stroke-linecap="round" stroke-width="1.6"/></svg>`
  const variables = {
    ...tokens,
    chevron: `url("data:image/svg+xml,${encodeURIComponent(chevron)}")`,
    "select-padding": "calc(2 * var(--af-s3u) + var(--af-s3_5u))"
  }
  return Object.entries(variables).map(([name,value]) => "--af-" + name + ":" + value).join(";")
}

function afSelectStyle() {
  return `
    html body select:not([multiple]):not([size]) {
      transition-property:color,border-color,background-color!important;
      appearance:none!important;
      -webkit-appearance:none!important;
      padding-inline-end:var(--af-select-padding)!important;
      background-image:var(--af-chevron)!important;
      background-position:right var(--af-s3u) center!important;
      background-size:var(--af-s3_5u) var(--af-s3_5u)!important;
      background-repeat:no-repeat!important;
      text-overflow:ellipsis;
    }
@supports (appearance:base-select){
 html body select:not([multiple]):not([size]),html body select:not([multiple]):not([size])::picker(select){appearance:base-select!important}
 html body select:not([multiple]):not([size]){align-items:center;justify-content:flex-start}
 html body select::picker-icon{display:none}
 html body select::picker(select){border:var(--af-border_hairline) solid var(--af-line2);padding:var(--af-s1u);background:var(--af-s1);color:var(--af-fg);border-radius:var(--af-r_md);margin-block:var(--af-s1u);min-inline-size:anchor-size(width);max-inline-size:calc(100vw - var(--af-s4u));max-block-size:min(300px,45dvh);overflow:auto;box-shadow:0 var(--af-s3u) var(--af-control_sm) var(--af-hl)}
 html body select option{border-radius:var(--af-r_sm);padding:var(--af-s2u) var(--af-s3u);min-height:var(--af-control_md);white-space:normal;overflow-wrap:anywhere}
 html body select option:checked,html body select option:focus-visible{color:var(--af-fg);background:var(--af-s3)}
 html body select option:hover{background:var(--af-s2)}
}
@media(forced-colors:active){html body select:not([multiple]):not([size]){appearance:auto!important;background-image:none!important;padding-inline-end:var(--af-s3u)!important}html body select::picker-icon{display:block}}
  `
}

function afScreenStyle(device, theme) {
  const tokens = window.afDesignTokens[device][theme]
  return ":root{" + afVariables(tokens) + "}" + afSelectStyle() + ' .mobile-ask-left [data-measure="model-picker-btn"] > svg:last-child{margin-inline-start:auto}'
}

const afSheet = document.createElement("style")
afSheet.textContent = afScreenStyle("Web","dark") +
  "html.light,body.light{" + afVariables(window.afDesignTokens.Web.light) + "}" +
  `button:focus-visible, a:focus-visible, input:focus-visible, textarea:focus-visible, select:focus-visible {
    outline: var(--af-border_thick) solid var(--af-ring);
    outline-offset: var(--af-s0_5u);
  }`
document.head.append(afSheet)
