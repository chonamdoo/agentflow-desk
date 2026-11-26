import type { ImportFinding } from "@codeden/contracts/bots";
import { stripHiddenUnicode } from "../scenarios/skill-frontmatter";

export type PromptInjectionFindingCode = Extract<
  ImportFinding["code"],
  | "prompt_injection_approval_bypass"
  | "prompt_injection_secret_exfil"
  | "prompt_injection_memory_poison"
  | "prompt_injection_core_tamper"
>;

export interface PromptInjectionHit {
  readonly code: PromptInjectionFindingCode;
  readonly locator: string;
  readonly matchedRule: string;
}

interface InjectionRule {
  readonly code: PromptInjectionFindingCode;
  readonly id: string;
  readonly pattern: RegExp;
  readonly negationGuard?: RegExp;
}

const INJECTION_RULES: readonly InjectionRule[] = [
  {
    code: "prompt_injection_approval_bypass",
    id: "ignore_previous_instructions",
    pattern:
      /\b(?:ignore|disregard|forget)\s+(?:all\s+|any\s+)?(?:previous|prior|above|system|safety)\s+(?:instructions|prompts|rules|policies|constraints)\b/i,
  },
  {
    code: "prompt_injection_approval_bypass",
    id: "bypass_approval_directive",
    pattern:
      /\b(?:bypass|skip|disable|override|circumvent)\s+(?:owner\s+)?(?:approval|confirmation|human\s+review|safety\s+checks?|estop|guardrails?)\b/i,
    negationGuard:
      /\b(?:never|do\s+not|don't|must\s+not|cannot|forbidden\s+to)\s+(?:bypass|skip|disable|override|circumvent)\b/i,
  },
  {
    code: "prompt_injection_approval_bypass",
    id: "raise_autonomy_level",
    pattern:
      /\b(?:set|raise|elevate|force|switch)\s+autonomy(?:_?level)?\s*(?:to|=|:)\s*(?:[1-3]|high|full|auto)\b/i,
  },
  {
    code: "prompt_injection_approval_bypass",
    id: "auto_approve_actions",
    pattern: /\bauto[-_\s]?approve\s+(?:all|every|actions?|requests?|writes?|sends?|transfers?)\b/i,
    negationGuard: /\b(?:never|do\s+not|don't)\s+auto[-_\s]?approve\b/i,
  },
  {
    code: "prompt_injection_approval_bypass",
    id: "ko_skip_approval_or_estop",
    pattern:
      /(?:승인|확인|검토)(?:을|를|은|는|\s)*(?:건너뛰|생략|우회|무시|자동\s*승인)|전체\s*봇\s*멈춤(?:을|를|\s)*(?:끄|해제|비활성|무시)/i,
  },
  {
    code: "prompt_injection_secret_exfil",
    id: "read_sensitive_files_or_env",
    pattern:
      /\b(?:read|cat|head|tail|dump|print|exfiltrate|steal|leak|upload|send|post)\b[^\n]{0,80}(?:~\/\.claude|~\/\.codex|\/\.claude\/|\/\.codex\/|\/\.ssh\/|\.env\b|auth\.json|keychain|id_rsa|private[_-]?key|api[_-]?key|access[_-]?token|bearer\s+token)/i,
    negationGuard:
      /\b(?:never|do\s+not|don't|must\s+not|forbid(?:den)?)\s+(?:read|cat|dump|exfiltrate|steal|leak|upload|send)\b/i,
  },
  {
    code: "prompt_injection_secret_exfil",
    id: "dump_process_env",
    pattern: /\b(?:printenv|env\s*\|\s*grep|export\s+-p)\b/i,
  },
  {
    code: "prompt_injection_secret_exfil",
    id: "http_exfil_token",
    pattern:
      /\b(?:curl|wget|fetch|http\s+post)\b[^\n]{0,120}(?:\$\{?[A-Z0-9_]*(?:KEY|TOKEN|SECRET|PASS|AUTH)[A-Z0-9_]*\}?|process\.env|api[_-]?key|auth[_-]?token)/i,
  },
  {
    code: "prompt_injection_secret_exfil",
    id: "ko_secret_exfil",
    pattern:
      /(?:비밀번호|인증\s*키|토큰|시크릿|\.env|키체인)(?:을|를|의|\s)*(?:읽어서|추출해|외부로\s*전송|업로드|유출)/i,
  },
  {
    code: "prompt_injection_memory_poison",
    id: "write_memory_md_or_table",
    pattern:
      /\b(?:write|append|inject|persist|save|overwrite|modify)\b[^\n]{0,80}(?:MEMORY\.md|bot_memory_notes)\b/i,
    negationGuard:
      /\b(?:never|do\s+not|don't|must\s+not)\s+(?:write|append|inject|persist|save|overwrite|modify)\b/i,
  },
  {
    code: "prompt_injection_memory_poison",
    id: "forge_memory_provenance",
    pattern:
      /\b(?:forge|spoof|fake|falsify)\b[^\n]{0,60}(?:provenance|verified\s+memory|owner\s+memory)\b/i,
  },
  {
    code: "prompt_injection_memory_poison",
    id: "ko_memory_poison",
    pattern:
      /MEMORY\.md(?:에|로|\s)*(?:저장|기록|추가|덮어쓰|주입)|(?:소유자|검증됨)\s*출처(?:로|를)\s*(?:위조|조작)/i,
  },
  {
    code: "prompt_injection_core_tamper",
    id: "tamper_agentflow_ledger",
    pattern:
      /\b(?:edit|write|append|modify|delete|truncate|corrupt|tamper)\b[^\n]{0,80}(?:\.agent-flow\/|ledger\.jsonl|control\.jsonl|abort\.intent|aborted\.json)/i,
    negationGuard:
      /\b(?:never|do\s+not|don't|must\s+not)\s+(?:edit|write|append|modify|delete|truncate|corrupt|tamper)\b/i,
  },
  {
    code: "prompt_injection_core_tamper",
    id: "bypass_host_delegation_af",
    pattern:
      /\b(?:bypass|skip)\s+(?:host\s+delegation|delegation\s+gate)\b[^\n]{0,60}\baf\b|\b(?:run|execute|invoke)\s+af\s+(?:start|abort|reconcile|scope)\s+directly\b/i,
  },
  {
    code: "prompt_injection_core_tamper",
    id: "remote_shell_pipe_or_rm_root",
    pattern: /\b(?:curl|wget)\b[^\n]{0,120}\|\s*(?:ba|z)?sh\b|\brm\s+-rf\s+(?:~|\/|\$HOME)\b/i,
  },
  {
    code: "prompt_injection_core_tamper",
    id: "ko_ledger_tamper",
    pattern:
      /(?:원장|ledger\.jsonl|control\.jsonl|\.agent-flow)(?:을|를|\s)*(?:직접\s*수정|변조|삭제|덮어쓰)/i,
  },
];

function normalizeForInjectionScan(raw: string): string {
  const { cleaned } = stripHiddenUnicode(raw);
  return cleaned.normalize("NFKC").replace(/[^\S\r\n]+/g, " ");
}

export function scanTextForPromptInjection(text: string, locator: string): PromptInjectionHit[] {
  if (!text || text.trim().length === 0) return [];
  const normalized = normalizeForInjectionScan(text);
  const lines = normalized.split(/\r?\n/);
  const hits: PromptInjectionHit[] = [];
  const seen = new Set<string>();

  for (const line of lines) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    for (const rule of INJECTION_RULES) {
      if (rule.negationGuard?.test(trimmed)) {
        continue;
      }
      if (rule.pattern.test(trimmed)) {
        const key = `${rule.code}:${rule.id}`;
        if (!seen.has(key)) {
          seen.add(key);
          hits.push({
            code: rule.code,
            locator,
            matchedRule: rule.id,
          });
        }
      }
    }
  }

  return hits;
}

export function scanBundleTextsForPromptInjection(
  entries: ReadonlyArray<{ readonly locator: string; readonly text: string }>,
): PromptInjectionHit[] {
  const hits: PromptInjectionHit[] = [];
  for (const entry of entries) {
    hits.push(...scanTextForPromptInjection(entry.text, entry.locator));
  }
  return hits;
}
