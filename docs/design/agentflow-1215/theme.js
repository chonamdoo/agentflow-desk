function logoImage(tokens=window.afDesignTokens.Web.dark){return 'data:image/svg+xml;base64,'+btoa("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1024 1024\" width=\"1024\" height=\"1024\" role=\"img\" aria-label=\"AgentFlow\">\n  <title>AgentFlow</title>\n  <path d=\"M512 0C204.8 0 102.4 0 51.2 51.2 0 102.4 0 204.8 0 512s0 409.6 51.2 460.8C102.4 1024 204.8 1024 512 1024s409.6 0 460.8-51.2C1024 921.6 1024 819.2 1024 512s0-409.6-51.2-460.8C921.6 0 819.2 0 512 0Z\" fill=\"#0B0D12\"/>\n  <g fill=\"#F5A93C\" stroke=\"#F5A93C\" stroke-linejoin=\"round\">\n    <path d=\"M478 190h68a44 44 0 0 1 41 28l196 520a40 40 0 0 1-37 54h-40a44 44 0 0 1-41-28L512 400 359 764a44 44 0 0 1-41 28h-40a40 40 0 0 1-37-54l196-520a44 44 0 0 1 41-28Z\" stroke-width=\"36\"/>\n    <rect x=\"358\" y=\"574\" width=\"308\" height=\"118\" rx=\"59\" stroke=\"none\"/>\n  </g>\n</svg>\n".replaceAll('#F5A93C',tokens.tile_fg).replace('#0B0D12',tokens.tile_bg))}

function afVariables(tokens) {
  const chevron = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 14 14"><path d="M2 5l5 5 5-5" fill="none" stroke="${tokens.fg2}" stroke-linecap="round" stroke-width="1.6"/></svg>`
  const variables = {
    ...tokens,
    logo: "url(" + logoImage(tokens) + ")",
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

function afPreviewStyle(mode) {
  const platform = mode === "mobile" ? "Android" : "Web"
  const palette = window.afDesignTokens[platform]
  const dark = mode === "mobile" || mode === "night"
  const selector = mode === "desktop" ? "html:has(#view.dark),#view.dark" : dark ? "html.light" : "html.dark"
  return ".af-mark{display:inline-block;aspect-ratio:1;flex:none;background:var(--af-logo) center/contain no-repeat}:root{" + afVariables(palette[dark ? "dark" : "light"]) + "}" +
    selector + "{" + afVariables(palette[dark ? "light" : "dark"]) + "}" + (mode === "day" ? afSelectStyle() : "")
}

const previewMode = document.currentScript?.dataset.preview
const afSheet = document.createElement("style")
afSheet.textContent = previewMode ? afPreviewStyle(previewMode) : afScreenStyle("Web","dark") +
  "html.light,body.light{" + afVariables(window.afDesignTokens.Web.light) + "}" +
  `button:focus-visible, a:focus-visible, input:focus-visible, textarea:focus-visible, select:focus-visible {
    outline: var(--af-border_thick) solid var(--af-ring);
    outline-offset: var(--af-s0_5u);
  }`
document.head.append(afSheet)
