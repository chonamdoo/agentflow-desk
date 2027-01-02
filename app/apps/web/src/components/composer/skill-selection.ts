const INLINE_SLASH_SKILL_RE = /(?:^|\s)\/skill:([a-zA-Z0-9_-]{1,64})(?=\s|$)/g;
const LEADING_SLASH_SKILL_RE = /^\s*\/skill:([a-zA-Z0-9_-]{1,64})(?=\s|$)/;

const MAX_PINNED_COMPOSER_SKILLS = 24;

export function dedupeSkillIds(ids: readonly string[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const raw of ids) {
    const trimmed = raw.trim();
    if (!trimmed || seen.has(trimmed)) continue;
    seen.add(trimmed);
    out.push(trimmed);
    if (out.length >= MAX_PINNED_COMPOSER_SKILLS) break;
  }
  return out;
}

export function extractInlineSlashSkills(text: string): string[] {
  const found: string[] = [];
  const seen = new Set<string>();
  INLINE_SLASH_SKILL_RE.lastIndex = 0;
  let match = INLINE_SLASH_SKILL_RE.exec(text);
  while (match !== null) {
    const slug = match[1]?.trim();
    if (slug && !seen.has(slug)) {
      seen.add(slug);
      found.push(slug);
    }
    match = INLINE_SLASH_SKILL_RE.exec(text);
  }
  return found;
}

export function hasUnappliedTrailingSlashSkill(text: string): boolean {
  const allMatches = Array.from(text.matchAll(INLINE_SLASH_SKILL_RE));
  if (allMatches.length === 0) return false;
  if (allMatches.length >= 2) return true;
  return !LEADING_SLASH_SKILL_RE.test(text);
}

export function stripInlineSlashSkills(text: string): string {
  return text
    .replace(INLINE_SLASH_SKILL_RE, " ")
    .replace(/[ \t]{2,}/g, " ")
    .trimStart();
}
