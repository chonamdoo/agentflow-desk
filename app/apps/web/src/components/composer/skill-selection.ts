const INLINE_SLASH_SKILL_PATTERN = /(^|[ \t\r\n])\/skill:([a-zA-Z0-9_-]{1,64})(?=[ \t\r\n]|$)/;
const LEADING_SLASH_SKILL_RE = /^\s*\/skill:([a-zA-Z0-9_-]{1,64})(?=\s|$)/;

const MAX_PINNED_COMPOSER_SKILLS = 24;

function createInlineSlashSkillRe(): RegExp {
  return new RegExp(INLINE_SLASH_SKILL_PATTERN.source, "g");
}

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

export function hasUnappliedTrailingSlashSkill(text: string): boolean {
  const allMatches = Array.from(text.matchAll(createInlineSlashSkillRe()));
  if (allMatches.length === 0) return false;
  if (allMatches.length >= 2) return true;
  return !LEADING_SLASH_SKILL_RE.test(text);
}

function removeTokenPreservingSpacing(
  source: string,
  tokenStart: number,
  tokenEnd: number,
): string {
  const prevChar = tokenStart > 0 ? source[tokenStart - 1] : "";
  const prevPrevChar = tokenStart > 1 ? source[tokenStart - 2] : "";
  const nextChar = tokenEnd < source.length ? source[tokenEnd] : "";
  const prevIsHorizontal = prevChar === " " || prevChar === "\t";
  const nextIsHorizontal = nextChar === " " || nextChar === "\t";
  const prevFollowsLineStart =
    tokenStart <= 1 ||
    prevPrevChar === "\n" ||
    prevPrevChar === "\r" ||
    prevPrevChar === " " ||
    prevPrevChar === "\t";

  if (nextIsHorizontal) {
    if (prevIsHorizontal && !prevFollowsLineStart) {
      return `${source.slice(0, tokenStart - 1)}${source.slice(tokenEnd)}`;
    }
    return `${source.slice(0, tokenStart)}${source.slice(tokenEnd + 1)}`;
  }
  if (prevIsHorizontal) {
    return `${source.slice(0, tokenStart - 1)}${source.slice(tokenEnd)}`;
  }
  if (nextChar === "\n") {
    return `${source.slice(0, tokenStart)}${source.slice(tokenEnd + 1)}`;
  }
  if (nextChar === "\r" && source[tokenEnd + 1] === "\n") {
    return `${source.slice(0, tokenStart)}${source.slice(tokenEnd + 2)}`;
  }
  if (prevChar === "\n") {
    const cutStart = prevPrevChar === "\r" ? tokenStart - 2 : tokenStart - 1;
    return `${source.slice(0, cutStart)}${source.slice(tokenEnd)}`;
  }
  return `${source.slice(0, tokenStart)}${source.slice(tokenEnd)}`;
}

export function promoteInlineSlashSkills(
  text: string,
  existingSelectedSkills: readonly string[] = [],
  isAllowedSlug?: (slug: string) => boolean,
): {
  readonly nextSelectedSkills: string[];
  readonly promotedSkills: string[];
  readonly nextText: string;
} {
  const nextSelectedSkills = dedupeSkillIds(existingSelectedSkills);
  const accepted = new Set(nextSelectedSkills);
  const promotedSkills: string[] = [];
  let working = text;
  let searchFrom = 0;

  while (searchFrom <= working.length) {
    const matcher = createInlineSlashSkillRe();
    matcher.lastIndex = searchFrom;
    const match = matcher.exec(working);
    if (!match) break;
    const sep = match[1] ?? "";
    const slug = (match[2] ?? "").trim();
    const tokenStart = match.index + sep.length;
    const tokenEnd = match.index + match[0].length;

    let shouldRemove = false;
    if (slug && (!isAllowedSlug || isAllowedSlug(slug))) {
      if (accepted.has(slug)) {
        shouldRemove = true;
      } else if (nextSelectedSkills.length < MAX_PINNED_COMPOSER_SKILLS) {
        accepted.add(slug);
        nextSelectedSkills.push(slug);
        promotedSkills.push(slug);
        shouldRemove = true;
      }
    }

    if (shouldRemove) {
      const nextWorking = removeTokenPreservingSpacing(working, tokenStart, tokenEnd);
      const removedBeforeToken = Math.max(
        0,
        working.length - nextWorking.length - (tokenEnd - tokenStart),
      );
      working = nextWorking;
      searchFrom = Math.max(0, tokenStart - removedBeforeToken);
    } else {
      searchFrom = tokenEnd;
    }
  }

  return {
    nextSelectedSkills,
    promotedSkills,
    nextText: working,
  };
}
