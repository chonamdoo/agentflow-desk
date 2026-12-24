const LEGACY_OWNER_CONFIRM_RE = /^Owner confirmation required(?:\s*\(L[0-3]\))?\s*:?\s*/i;
const LEGACY_PROJECT_TAG_RE = /\s*\[project:\s*[^\]]+\]/gi;
const LEGACY_PAREN_TIER_RE = /\s*\(L[0-3]\)/g;
const LEGACY_STANDALONE_TIER_RE = /(?<![A-Za-z0-9_/-])L[0-3](?![A-Za-z0-9_-])/g;
const LEGACY_AF_DELEGATE_RE = /\baf_delegate(?:_only)?\b/gi;
const LEGACY_AF_RUN_RE = /\baf_run\b/gi;
const LEGACY_RUN_DONE_RE = /\brun\.done\b/gi;
const LEGACY_STANDALONE_AF_RE = /(?<![A-Za-z0-9_/-])af(?![A-Za-z0-9_/-])/gi;
const LEGACY_BRAND_RE = /(?<![A-Za-z0-9_/@-])codeden(?![A-Za-z0-9_/-])/gi;
const LEGACY_PRODUCT_NAME_RE = /(?<![A-Za-z0-9_/@.-])Agent ?Flow(?: Desk)?(?![A-Za-z0-9_/-])(?! Core)/g;
const LEGACY_JARGON_HINT_RE =
  /owner confirmation required|\[project:|(?<![A-Za-z0-9_/-])L[0-3](?![A-Za-z0-9_-])|af에 위임|af_delegate|af_run|run\.done|(?<![A-Za-z0-9_/-])af(?![A-Za-z0-9_/-])|(?<![A-Za-z0-9_/@-])codeden(?![A-Za-z0-9_/-])/i;

function cleanLegacyJargon(text: string): string {
  return text
    .replace(LEGACY_PROJECT_TAG_RE, "")
    .replace(/af에 위임할/gi, "프로젝트에 맡길")
    .replace(/af에 위임하/gi, "프로젝트에 맡기")
    .replace(/af에 위임한/gi, "프로젝트에 맡긴")
    .replace(/af에 위임합/gi, "프로젝트에 맡깁")
    .replace(/af에 위임해/gi, "프로젝트에 맡겨")
    .replace(/af에 위임/gi, "프로젝트에 맡기기")
    .replace(LEGACY_AF_DELEGATE_RE, "작업 맡기기")
    .replace(LEGACY_AF_RUN_RE, "프로젝트 작업")
    .replace(LEGACY_RUN_DONE_RE, "완료 검증")
    .replace(LEGACY_BRAND_RE, "Nara")
    .replace(LEGACY_PAREN_TIER_RE, "")
    .replace(LEGACY_STANDALONE_TIER_RE, "")
    .replace(LEGACY_STANDALONE_AF_RE, "")
    .replace(/\s{2,}/g, " ")
    .replace(/\s+([.,·:])/g, "$1")
    .trim();
}

function sanitizeLine(line: string): string {
  const trimmed = line.trim();
  if (LEGACY_OWNER_CONFIRM_RE.test(trimmed)) {
    const rest = cleanLegacyJargon(trimmed.replace(LEGACY_OWNER_CONFIRM_RE, ""));
    return rest.length > 0 ? `실행 전 확인이 필요합니다 · ${rest}` : "실행 전 확인이 필요합니다";
  }
  if (!LEGACY_JARGON_HINT_RE.test(line)) {
    return line;
  }
  return cleanLegacyJargon(line);
}

export function sanitizeBotSummaryDisplay(raw: string): string {
  const named = raw.replace(LEGACY_PRODUCT_NAME_RE, "Nara");
  if (!LEGACY_JARGON_HINT_RE.test(named)) {
    return named;
  }
  return named.split("\n").map(sanitizeLine).join("\n");
}
