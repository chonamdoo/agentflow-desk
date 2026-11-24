import { createHash } from "node:crypto";
import {
  type CompiledPageBundle,
  CompiledPageBundleSchema,
  type InertLinkRecord,
  MAX_PAGE_DATA_SNAPSHOT_BYTES,
  MAX_PAGE_SOURCE_BYTES,
  PAGE_COMPILER_VERSION,
  type PageAssetRef,
  type PageBlock,
  type PageBlockSpecV1,
  type PageCompileInput,
  PageCompileInputSchema,
  type PageDataSnapshot,
  PageDataSnapshotSchema,
} from "../../../../../packages/contracts/src/p45-pages";

export class PageCompileError extends Error {
  readonly code: string;

  constructor(code: string, message: string) {
    super(message);
    this.name = "PageCompileError";
    this.code = code;
  }
}

const SECRET_PATTERNS: ReadonlyArray<{ id: string; re: RegExp }> = [
  { id: "github_pat", re: /\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}\b/ },
  { id: "github_fine_pat", re: /\bgithub_pat_[A-Za-z0-9_]{20,}\b/ },
  { id: "openai_or_anthropic_key", re: /\bsk-(?:ant-|proj-)?[A-Za-z0-9_-]{20,}\b/ },
  { id: "xai_key", re: /\bxai-[A-Za-z0-9_-]{20,}\b/ },
  { id: "aws_access_key", re: /\bAKIA[0-9A-Z]{16}\b/ },
  { id: "slack_token", re: /\bxox[baprs]-[A-Za-z0-9-]{10,}\b/ },
  { id: "pem_private_key", re: /-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----/ },
  { id: "jwt_token", re: /\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b/ },
  { id: "bearer_token", re: /\bBearer\s+[A-Za-z0-9._~+/=-]{20,}\b/i },
];

export function detectSecretLeaks(input: string): string[] {
  const hits: string[] = [];
  for (const p of SECRET_PATTERNS) {
    if (p.re.test(input)) {
      hits.push(p.id);
    }
  }
  return hits;
}

export function sha256Hex(value: string | Buffer): string {
  return createHash("sha256").update(value).digest("hex");
}

export function canonicalJson(value: unknown): string {
  if (value === null || typeof value !== "object") {
    return JSON.stringify(value);
  }
  if (Array.isArray(value)) {
    return `[${value.map((item) => canonicalJson(item)).join(",")}]`;
  }
  const entries = Object.entries(value as Record<string, unknown>)
    .filter(([, v]) => v !== undefined)
    .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
  return `{${entries.map(([k, v]) => `${JSON.stringify(k)}:${canonicalJson(v)}`).join(",")}}`;
}

export function escapeHtml(raw: string): string {
  return raw
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}

function decodeHtmlEntitiesOnce(raw: string): string {
  return raw
    .replace(/&#x([0-9a-f]+);?/gi, (_, hex: string) => {
      const code = Number.parseInt(hex, 16);
      return Number.isFinite(code) && code > 0 && code <= 0x10ffff
        ? String.fromCodePoint(code)
        : "";
    })
    .replace(/&#([0-9]+);?/g, (_, dec: string) => {
      const code = Number.parseInt(dec, 10);
      return Number.isFinite(code) && code > 0 && code <= 0x10ffff
        ? String.fromCodePoint(code)
        : "";
    })
    .replaceAll("&colon;", ":")
    .replaceAll("&tab;", "\t")
    .replaceAll("&newline;", "\n")
    .replaceAll("&quot;", '"')
    .replaceAll("&apos;", "'")
    .replaceAll("&lt;", "<")
    .replaceAll("&gt;", ">")
    .replaceAll("&amp;", "&");
}

const ALLOWED_HTML_TAGS = new Set([
  "article",
  "aside",
  "b",
  "blockquote",
  "br",
  "caption",
  "code",
  "dd",
  "details",
  "div",
  "dl",
  "dt",
  "em",
  "figcaption",
  "figure",
  "footer",
  "h1",
  "h2",
  "h3",
  "h4",
  "h5",
  "h6",
  "header",
  "hr",
  "i",
  "img",
  "li",
  "main",
  "mark",
  "nav",
  "ol",
  "p",
  "pre",
  "section",
  "small",
  "span",
  "strong",
  "sub",
  "summary",
  "sup",
  "table",
  "tbody",
  "td",
  "tfoot",
  "th",
  "thead",
  "time",
  "tr",
  "ul",
]);

const VOID_HTML_TAGS = new Set(["br", "hr", "img"]);

const STRIP_WITH_BODY_TAGS = new Set([
  "script",
  "style",
  "iframe",
  "object",
  "embed",
  "form",
  "base",
  "meta",
  "link",
  "noscript",
  "template",
  "foreignobject",
  "applet",
  "audio",
  "video",
  "source",
  "track",
]);

const SAFE_IMG_DATA_RE = /^data:image\/(?:png|jpeg|webp);base64,[A-Za-z0-9+/=]+$/i;
const SAFE_BLOB_URL_RE = /^blob:[a-z0-9+.-]+:\/\/[^\s"'<>]+$/i;
const SAFE_CLASS_RE = /^[A-Za-z0-9 _-]{1,120}$/;

function stripControlAndSpaces(raw: string): string {
  let out = "";
  for (let i = 0; i < raw.length; i += 1) {
    const code = raw.charCodeAt(i);
    if (code > 0x20) {
      out += raw[i] ?? "";
    }
  }
  return out;
}

function isSafeImageSrc(raw: string): boolean {
  const normalized = stripControlAndSpaces(decodeHtmlEntitiesOnce(raw));
  return SAFE_IMG_DATA_RE.test(normalized) || SAFE_BLOB_URL_RE.test(normalized);
}

function isDangerousHref(raw: string): boolean {
  const normalized = stripControlAndSpaces(decodeHtmlEntitiesOnce(raw)).toLowerCase();
  return (
    normalized.startsWith("javascript:") ||
    normalized.startsWith("vbscript:") ||
    normalized.startsWith("data:")
  );
}

function parseAttributes(attrChunk: string): Array<{ name: string; value: string }> {
  const attrs: Array<{ name: string; value: string }> = [];
  const re = /([^\s=/>"'`]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+)))?/g;
  for (const match of attrChunk.matchAll(re)) {
    const rawName = match[1];
    if (!rawName) continue;
    const name = rawName.toLowerCase();
    const value = match[2] ?? match[3] ?? match[4] ?? "";
    attrs.push({ name, value });
  }
  return attrs;
}

function sanitizeHtmlSubset(rawHtml: string): { html: string; inertLinks: InertLinkRecord[] } {
  const inertLinks: InertLinkRecord[] = [];
  const withoutComments = rawHtml.replace(/<!--[\s\S]*?-->/g, "");
  const out: string[] = [];
  const strippedStack: string[] = [];
  const anchorStack: Array<{ href: string; labelParts: string[] }> = [];

  let cursor = 0;
  while (cursor < withoutComments.length) {
    const lt = withoutComments.indexOf("<", cursor);
    if (lt === -1) {
      const text = withoutComments.slice(cursor);
      if (strippedStack.length === 0) {
        const escaped = escapeHtml(text);
        if (anchorStack.length > 0) {
          anchorStack[anchorStack.length - 1]?.labelParts.push(text);
        }
        out.push(escaped);
      }
      break;
    }

    if (lt > cursor) {
      const text = withoutComments.slice(cursor, lt);
      if (strippedStack.length === 0) {
        const escaped = escapeHtml(text);
        if (anchorStack.length > 0) {
          anchorStack[anchorStack.length - 1]?.labelParts.push(text);
        }
        out.push(escaped);
      }
    }

    const gt = withoutComments.indexOf(">", lt + 1);
    if (gt === -1) {
      break;
    }

    const token = withoutComments.slice(lt + 1, gt).trim();
    cursor = gt + 1;
    if (token.length === 0 || token.startsWith("!") || token.startsWith("?")) {
      continue;
    }

    const isClosing = token.startsWith("/");
    const tagBody = isClosing ? token.slice(1).trim() : token;
    const nameMatch = /^([A-Za-z][A-Za-z0-9:-]*)/.exec(tagBody);
    if (!nameMatch?.[1]) {
      continue;
    }
    const tagName = nameMatch[1].toLowerCase();
    const attrPart = tagBody.slice(nameMatch[1].length);

    if (strippedStack.length > 0) {
      if (isClosing && strippedStack[strippedStack.length - 1] === tagName) {
        strippedStack.pop();
      } else if (!isClosing && STRIP_WITH_BODY_TAGS.has(tagName) && !tagBody.endsWith("/")) {
        strippedStack.push(tagName);
      }
      continue;
    }

    if (STRIP_WITH_BODY_TAGS.has(tagName)) {
      if (
        !isClosing &&
        !tagBody.endsWith("/") &&
        tagName !== "base" &&
        tagName !== "meta" &&
        tagName !== "link" &&
        tagName !== "embed" &&
        tagName !== "source" &&
        tagName !== "track"
      ) {
        strippedStack.push(tagName);
      }
      continue;
    }

    if (tagName === "a") {
      if (isClosing) {
        const frame = anchorStack.pop();
        if (frame) {
          inertLinks.push({
            originalHref: frame.href,
            label: frame.labelParts.join("").trim().slice(0, 500),
          });
          out.push("</span>");
        }
      } else {
        const attrs = parseAttributes(attrPart);
        const hrefAttr = attrs.find((a) => a.name === "href")?.value ?? "";
        const safeHref = isDangerousHref(hrefAttr)
          ? "blocked:unsafe-scheme"
          : hrefAttr.slice(0, 2048);
        anchorStack.push({ href: safeHref, labelParts: [] });
        out.push(`<span class="p45-inert-link" data-inert-href="${escapeHtml(safeHref)}">`);
      }
      continue;
    }

    if (!ALLOWED_HTML_TAGS.has(tagName)) {
      continue;
    }

    if (isClosing) {
      if (!VOID_HTML_TAGS.has(tagName)) {
        out.push(`</${tagName}>`);
      }
      continue;
    }

    const attrs = parseAttributes(attrPart);
    const keptAttrs: string[] = [];
    let validElement = true;
    for (const attr of attrs) {
      if (attr.name.startsWith("on") || attr.name === "style" || attr.name === "srcdoc") {
        continue;
      }
      if (attr.name === "class" && SAFE_CLASS_RE.test(attr.value)) {
        const safeClasses = attr.value
          .split(/\s+/)
          .filter((cls) => cls.length > 0 && cls.toLowerCase() !== "p45-inert-link")
          .join(" ");
        if (safeClasses.length > 0) {
          keptAttrs.push(`class="${escapeHtml(safeClasses)}"`);
        }
      } else if (attr.name === "title" || attr.name === "alt" || attr.name === "aria-label") {
        keptAttrs.push(`${attr.name}="${escapeHtml(attr.value.slice(0, 240))}"`);
      } else if (attr.name === "open" && tagName === "details") {
        keptAttrs.push("open");
      } else if (
        (attr.name === "colspan" || attr.name === "rowspan") &&
        (tagName === "td" || tagName === "th")
      ) {
        if (/^[1-9][0-9]?$/.test(attr.value)) {
          keptAttrs.push(`${attr.name}="${attr.value}"`);
        }
      } else if (attr.name === "src" && tagName === "img") {
        if (isSafeImageSrc(attr.value)) {
          keptAttrs.push(`src="${escapeHtml(attr.value)}"`);
        } else {
          validElement = false;
        }
      } else if (
        attr.name === "data-col" ||
        attr.name === "data-kpi-id" ||
        attr.name === "data-slide-id"
      ) {
        if (/^[A-Za-z0-9._:-]{1,80}$/.test(attr.value)) {
          keptAttrs.push(`${attr.name}="${escapeHtml(attr.value)}"`);
        }
      }
    }

    if (!validElement) {
      continue;
    }
    const attrSuffix = keptAttrs.length > 0 ? ` ${keptAttrs.join(" ")}` : "";
    out.push(`<${tagName}${attrSuffix}>`);
  }

  while (anchorStack.length > 0) {
    const frame = anchorStack.pop();
    if (frame) {
      inertLinks.push({
        originalHref: frame.href,
        label: frame.labelParts.join("").trim().slice(0, 500),
      });
      out.push("</span>");
    }
  }

  return { html: out.join(""), inertLinks };
}

function renderSvgChart(block: Extract<PageBlock, { kind: "SvgChart" }>): string {
  const width = block.width;
  const height = block.height;
  const pad = 24;
  const plotW = Math.max(40, width - pad * 2);
  const plotH = Math.max(24, height - pad * 2);
  const values = block.points.map((p) => p.value);
  const minVal = Math.min(0, ...values);
  const maxVal = Math.max(1, ...values);
  const span = maxVal - minVal || 1;

  const elements: string[] = [];
  if (block.chartType === "bar") {
    const step = plotW / block.points.length;
    const barW = Math.max(4, step * 0.72);
    for (let i = 0; i < block.points.length; i += 1) {
      const pt = block.points[i];
      if (!pt) continue;
      const ratio = (pt.value - minVal) / span;
      const barH = Math.max(1, Math.round(ratio * plotH));
      const x = Math.round(pad + i * step + (step - barW) / 2);
      const y = Math.round(pad + (plotH - barH));
      elements.push(
        `<rect x="${x}" y="${y}" width="${Math.round(barW)}" height="${barH}" rx="2" class="p45-chart-bar"><title>${escapeHtml(pt.label)}: ${escapeHtml(String(pt.value))}</title></rect>`,
      );
    }
  } else {
    const coords = block.points.map((pt, idx) => {
      const x =
        block.points.length === 1
          ? pad + plotW / 2
          : pad + (idx / (block.points.length - 1)) * plotW;
      const y = pad + plotH - ((pt.value - minVal) / span) * plotH;
      return `${Math.round(x)},${Math.round(y)}`;
    });
    elements.push(`<polyline fill="none" class="p45-chart-line" points="${coords.join(" ")}" />`);
  }

  return `<figure class="p45-block p45-chart"><figcaption>${escapeHtml(block.title)}</figcaption><svg viewBox="0 0 ${width} ${height}" width="${width}" height="${height}" role="img" aria-label="${escapeHtml(block.title)}">${elements.join("")}</svg></figure>`;
}

function renderBlock(
  block: PageBlock,
  snapshot: PageDataSnapshot,
  assetById: ReadonlyMap<string, PageAssetRef>,
): string {
  switch (block.kind) {
    case "KpiGrid": {
      const heading = block.title ? `<h2>${escapeHtml(block.title)}</h2>` : "";
      const cards = block.items
        .map(
          (item) =>
            `<div class="p45-kpi-card" data-kpi-id="${escapeHtml(item.id)}"><div class="p45-kpi-label">${escapeHtml(item.label)}</div><div class="p45-kpi-value">${escapeHtml(String(item.value))}${item.unit ? ` <span class="p45-kpi-unit">${escapeHtml(item.unit)}</span>` : ""}</div></div>`,
        )
        .join("");
      return `<section class="p45-block p45-kpi-grid">${heading}<div class="p45-grid">${cards}</div></section>`;
    }
    case "DataTable": {
      const heading = block.title ? `<h2>${escapeHtml(block.title)}</h2>` : "";
      const headCells = block.columns
        .map((c) => `<th data-col="${escapeHtml(c.key)}">${escapeHtml(c.label)}</th>`)
        .join("");
      const previewRows = snapshot.rows.slice(0, block.maxPreviewRows);
      const bodyRows = previewRows
        .map((row) => {
          const cells = block.columns
            .map((c) => {
              const raw = row[c.key];
              const text = raw === null || raw === undefined ? "" : String(raw);
              return `<td>${escapeHtml(text)}</td>`;
            })
            .join("");
          return `<tr>${cells}</tr>`;
        })
        .join("");
      return `<section class="p45-block p45-table-wrap">${heading}<table class="p45-table"><thead><tr>${headCells}</tr></thead><tbody>${bodyRows}</tbody></table></section>`;
    }
    case "SvgChart":
      return renderSvgChart(block);
    case "Callout":
      return `<aside class="p45-block p45-callout p45-callout-${block.tone}"><strong>${escapeHtml(block.title)}</strong><p>${escapeHtml(block.body)}</p></aside>`;
    case "TabsCssOnly": {
      const tabsHtml = block.tabs
        .map(
          (tab, idx) =>
            `<details class="p45-tab"${idx === 0 ? " open" : ""}><summary>${escapeHtml(tab.label)}</summary><div class="p45-tab-body">${escapeHtml(tab.body)}</div></details>`,
        )
        .join("");
      return `<section class="p45-block p45-tabs">${tabsHtml}</section>`;
    }
    case "SlideDeck": {
      const heading = block.title ? `<h2>${escapeHtml(block.title)}</h2>` : "";
      const slidesHtml = block.slides
        .map((slide) => {
          const asset = slide.assetId ? assetById.get(slide.assetId) : undefined;
          const imgHtml =
            asset?.dataUri && isSafeImageSrc(asset.dataUri)
              ? `<img class="p45-slide-img" src="${escapeHtml(asset.dataUri)}" alt="${escapeHtml(slide.heading)}">`
              : "";
          const captionHtml = slide.caption
            ? `<p class="p45-slide-caption">${escapeHtml(slide.caption)}</p>`
            : "";
          return `<article class="p45-slide" data-slide-id="${escapeHtml(slide.id)}">${imgHtml}<h3>${escapeHtml(slide.heading)}</h3><p>${escapeHtml(slide.body)}</p>${captionHtml}</article>`;
        })
        .join("");
      return `<section class="p45-block p45-deck">${heading}<div class="p45-slides">${slidesHtml}</div></section>`;
    }
  }
}

const SCOPED_PAGE_CSS = [
  ":root{color-scheme:light dark;font-family:system-ui,-apple-system,sans-serif}",
  "body{margin:0;padding:16px;background:#0f172a;color:#e2e8f0;line-height:1.5}",
  ".p45-page{max-width:960px;margin:0 auto;display:grid;gap:16px}",
  ".p45-block{background:#1e293b;border:1px solid #334155;border-radius:10px;padding:14px}",
  ".p45-grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(160px,1fr));gap:12px}",
  ".p45-kpi-card{background:#0f172a;border:1px solid #334155;border-radius:8px;padding:12px}",
  ".p45-kpi-label{font-size:12px;color:#94a3b8}",
  ".p45-kpi-value{font-size:22px;font-weight:700;margin-top:4px}",
  ".p45-table{width:100%;border-collapse:collapse;font-size:13px}",
  ".p45-table th,.p45-table td{padding:6px 8px;border-bottom:1px solid #334155;text-align:left}",
  ".p45-chart-bar{fill:#38bdf8}",
  ".p45-chart-line{stroke:#38bdf8;stroke-width:2}",
  ".p45-callout{border-left:4px solid #38bdf8}",
  ".p45-callout-warn{border-left-color:#f59e0b}",
  ".p45-callout-danger{border-left-color:#ef4444}",
  ".p45-callout-success{border-left-color:#22c55e}",
  ".p45-tab summary{cursor:pointer;font-weight:600;padding:6px 0}",
  ".p45-slides{display:grid;gap:12px;container-type:inline-size}",
  ".p45-slide{background:#0f172a;border:1px solid #334155;border-radius:8px;padding:3cqw}",
  ".p45-slide h3{font-size:clamp(16px,3.2cqw,24px);margin:0 0 8px}",
  ".p45-slide-img{max-width:100%;height:auto;border-radius:6px;display:block;margin-bottom:8px}",
  ".p45-inert-link{text-decoration:underline dotted;color:#7dd3fc}",
].join("\n");

function assertCssHasNoUnsafeDirectives(css: string): void {
  const collapsed = css.replace(/\\[0-9a-f]{1,6}\s?/gi, "").toLowerCase();
  if (
    collapsed.includes("@import") ||
    collapsed.includes("url(") ||
    collapsed.includes("expression(")
  ) {
    throw new PageCompileError(
      "E_UNSAFE_CSS",
      "CSS contains forbidden @import, url(), or expression() directive",
    );
  }
}

export function buildStrictPageCsp(styleSha256Base64: string): string {
  return `default-src 'none'; img-src data: blob:; style-src 'sha256-${styleSha256Base64}'; font-src 'none'; connect-src 'none'; frame-ancestors 'none'; form-action 'none'`;
}

export function buildStrictMetaCsp(styleSha256Base64: string): string {
  return `default-src 'none'; img-src data: blob:; style-src 'sha256-${styleSha256Base64}'; font-src 'none'; connect-src 'none'; form-action 'none'`;
}

export function compileSandboxedPage(rawInput: PageCompileInput): CompiledPageBundle {
  const input = PageCompileInputSchema.parse(rawInput);
  const dataSnapshot: PageDataSnapshot = PageDataSnapshotSchema.parse(
    input.dataSnapshot ?? { columns: [], rows: [], declaredKpis: [] },
  );
  const serializedSnapshot = canonicalJson(dataSnapshot);
  if (Buffer.byteLength(serializedSnapshot, "utf8") > MAX_PAGE_DATA_SNAPSHOT_BYTES) {
    throw new PageCompileError(
      "E_SNAPSHOT_TOO_LARGE",
      `dataSnapshot exceeds ${MAX_PAGE_DATA_SNAPSHOT_BYTES} bytes`,
    );
  }
  const snapshotSecrets = detectSecretLeaks(serializedSnapshot);
  if (snapshotSecrets.length > 0) {
    throw new PageCompileError(
      "E_SECRET_LEAK_DETECTED",
      `Secret pattern detected in dataSnapshot: ${snapshotSecrets.join(",")}`,
    );
  }

  for (const asset of input.assets) {
    if (asset.dataUri) {
      if (!isSafeImageSrc(asset.dataUri)) {
        throw new PageCompileError("E_UNSAFE_ASSET_URI", `Unsafe asset URI for ${asset.assetId}`);
      }
      const assetSecrets = detectSecretLeaks(asset.dataUri);
      if (assetSecrets.length > 0) {
        throw new PageCompileError(
          "E_SECRET_LEAK_DETECTED",
          `Secret pattern detected in asset ${asset.assetId}: ${assetSecrets.join(",")}`,
        );
      }
    }
  }

  let canonicalSource: string;
  let bodyHtml: string;
  let inertLinks: InertLinkRecord[] = [];

  if (input.sourceKind === "html_subset") {
    if (input.htmlSource === undefined) {
      throw new PageCompileError("E_MISSING_HTML_SOURCE", "htmlSource is required for html_subset");
    }
    if (Buffer.byteLength(input.htmlSource, "utf8") > MAX_PAGE_SOURCE_BYTES) {
      throw new PageCompileError(
        "E_SOURCE_TOO_LARGE",
        `htmlSource exceeds ${MAX_PAGE_SOURCE_BYTES} bytes`,
      );
    }
    const sourceSecrets = detectSecretLeaks(input.htmlSource);
    if (sourceSecrets.length > 0) {
      throw new PageCompileError(
        "E_SECRET_LEAK_DETECTED",
        `Secret pattern detected in htmlSource: ${sourceSecrets.join(",")}`,
      );
    }
    canonicalSource = input.htmlSource;
    const sanitized = sanitizeHtmlSubset(input.htmlSource);
    bodyHtml = `<main class="p45-page"><h1>${escapeHtml(input.title)}</h1>${sanitized.html}</main>`;
    inertLinks = sanitized.inertLinks;
  } else {
    if (!input.blocksSpec) {
      throw new PageCompileError(
        "E_MISSING_BLOCKS_SPEC",
        "blocksSpec is required for page_blocks_v1",
      );
    }
    const spec: PageBlockSpecV1 = input.blocksSpec;
    canonicalSource = canonicalJson(spec);
    if (Buffer.byteLength(canonicalSource, "utf8") > MAX_PAGE_SOURCE_BYTES) {
      throw new PageCompileError(
        "E_SOURCE_TOO_LARGE",
        `blocksSpec exceeds ${MAX_PAGE_SOURCE_BYTES} bytes`,
      );
    }
    const specSecrets = detectSecretLeaks(canonicalSource);
    if (specSecrets.length > 0) {
      throw new PageCompileError(
        "E_SECRET_LEAK_DETECTED",
        `Secret pattern detected in blocksSpec: ${specSecrets.join(",")}`,
      );
    }
    const assetMap = new Map<string, PageAssetRef>();
    for (const a of input.assets) assetMap.set(a.assetId, a);
    const subtitleHtml = spec.subtitle
      ? `<p class="p45-subtitle">${escapeHtml(spec.subtitle)}</p>`
      : "";
    const blocksHtml = spec.blocks.map((b) => renderBlock(b, dataSnapshot, assetMap)).join("");
    bodyHtml = `<main class="p45-page"><header><h1>${escapeHtml(spec.title)}</h1>${subtitleHtml}</header>${blocksHtml}</main>`;
  }

  const css = SCOPED_PAGE_CSS;
  assertCssHasNoUnsafeDirectives(css);
  const styleSha256 = createHash("sha256").update(css, "utf8").digest("base64");
  const cspHeader = buildStrictPageCsp(styleSha256);
  const metaCsp = buildStrictMetaCsp(styleSha256);

  const html = [
    "<!DOCTYPE html>",
    '<html lang="en">',
    "<head>",
    '<meta charset="utf-8">',
    `<meta http-equiv="Content-Security-Policy" content="${escapeHtml(metaCsp)}">`,
    `<title>${escapeHtml(input.title)}</title>`,
    `<style>${css}</style>`,
    "</head>",
    `<body>${bodyHtml}</body>`,
    "</html>",
  ].join("\n");

  const finalSecrets = detectSecretLeaks(html);
  if (finalSecrets.length > 0) {
    throw new PageCompileError(
      "E_SECRET_LEAK_DETECTED",
      `Secret pattern detected in compiled HTML: ${finalSecrets.join(",")}`,
    );
  }

  const normalizedAssets = [...input.assets].sort((a, b) =>
    a.assetId < b.assetId ? -1 : a.assetId > b.assetId ? 1 : 0,
  );
  const sourceSha256 = sha256Hex(canonicalSource);
  const dataSnapshotSha256 = sha256Hex(serializedSnapshot);
  const compiledSha256 = sha256Hex(html);
  const assetsSha256 = sha256Hex(canonicalJson(normalizedAssets));

  return CompiledPageBundleSchema.parse({
    pageId: input.pageId,
    botId: input.botId,
    version: input.version,
    compilerVersion: PAGE_COMPILER_VERSION,
    sourceKind: input.sourceKind,
    title: input.title,
    html,
    css,
    cspHeader,
    sandboxAttr: "",
    sourceSha256,
    dataSnapshotSha256,
    compiledSha256,
    assetsSha256,
    styleSha256,
    inertLinks,
    dataSnapshot,
    assets: normalizedAssets,
  });
}

export function verifyCompiledPageBundle(
  raw: unknown,
): { ok: true; bundle: CompiledPageBundle } | { ok: false; reason: string } {
  const parsed = CompiledPageBundleSchema.safeParse(raw);
  if (!parsed.success) {
    return { ok: false, reason: "invalid_bundle_schema" };
  }
  const bundle = parsed.data;
  if (sha256Hex(bundle.html) !== bundle.compiledSha256) {
    return { ok: false, reason: "compiled_html_hash_mismatch" };
  }
  if (sha256Hex(canonicalJson(bundle.dataSnapshot)) !== bundle.dataSnapshotSha256) {
    return { ok: false, reason: "data_snapshot_hash_mismatch" };
  }
  const expectedStyleSha = createHash("sha256").update(bundle.css, "utf8").digest("base64");
  if (expectedStyleSha !== bundle.styleSha256) {
    return { ok: false, reason: "style_hash_mismatch" };
  }
  if (bundle.cspHeader !== buildStrictPageCsp(bundle.styleSha256)) {
    return { ok: false, reason: "csp_header_mismatch" };
  }
  const expectedMetaTag = `<meta http-equiv="Content-Security-Policy" content="${escapeHtml(buildStrictMetaCsp(bundle.styleSha256))}">`;
  if (!bundle.html.includes(expectedMetaTag)) {
    return { ok: false, reason: "meta_csp_missing_or_mismatch" };
  }
  const normalizedAssets = [...bundle.assets].sort((a, b) =>
    a.assetId < b.assetId ? -1 : a.assetId > b.assetId ? 1 : 0,
  );
  if (sha256Hex(canonicalJson(normalizedAssets)) !== bundle.assetsSha256) {
    return { ok: false, reason: "assets_hash_mismatch" };
  }
  return { ok: true, bundle };
}
