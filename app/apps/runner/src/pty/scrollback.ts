function countNewlines(text: string): number {
  let n = 0;
  for (let i = text.indexOf("\n"); i !== -1; i = text.indexOf("\n", i + 1)) n++;
  return n;
}

export const MAX_UNFINISHED_ESCAPE_CHARS = 512 * 1024;
export const DEFAULT_AGENT_SCROLLBACK_CHARS = 1_280 * 1024;
export const SYNTHETIC_ST = "\x1b\\";

type EscapeMode = "ground" | "esc" | "csi" | "osc" | "osc_esc" | "str" | "str_esc";

function hasEscapeStart(text: string): boolean {
  for (let i = 0; i < text.length; i += 1) {
    const code = text.charCodeAt(i);
    if (
      code === 0x1b ||
      code === 0x90 ||
      code === 0x98 ||
      code === 0x9b ||
      code === 0x9d ||
      code === 0x9e ||
      code === 0x9f
    ) {
      return true;
    }
  }
  return false;
}

function stepEscapeMode(mode: EscapeMode, code: number): { next: EscapeMode; terminated: boolean } {
  if (mode === "ground") {
    if (code === 0x1b) return { next: "esc", terminated: false };
    if (code === 0x9b) return { next: "csi", terminated: false };
    if (code === 0x9d) return { next: "osc", terminated: false };
    if (code === 0x90 || code === 0x98 || code === 0x9e || code === 0x9f) {
      return { next: "str", terminated: false };
    }
    return { next: "ground", terminated: false };
  }
  if (mode === "esc") {
    if (code === 0x5b) return { next: "csi", terminated: false };
    if (code === 0x5d) return { next: "osc", terminated: false };
    if (code === 0x50 || code === 0x58 || code === 0x5e || code === 0x5f) {
      return { next: "str", terminated: false };
    }
    if (code >= 0x20 && code <= 0x2f) return { next: "esc", terminated: false };
    if (code === 0x1b) return { next: "esc", terminated: false };
    return { next: "ground", terminated: true };
  }
  if (mode === "csi") {
    if (code >= 0x20 && code <= 0x3f) return { next: "csi", terminated: false };
    if (code >= 0x40 && code <= 0x7e) return { next: "ground", terminated: true };
    if (code === 0x1b) return { next: "esc", terminated: false };
    if (code === 0x07 || code === 0x18 || code === 0x1a)
      return { next: "ground", terminated: true };
    return { next: "csi", terminated: false };
  }
  if (mode === "osc") {
    if (code === 0x07 || code === 0x9c || code === 0x18 || code === 0x1a) {
      return { next: "ground", terminated: true };
    }
    if (code === 0x1b) return { next: "osc_esc", terminated: false };
    return { next: "osc", terminated: false };
  }
  if (mode === "osc_esc") {
    if (code === 0x5c) return { next: "ground", terminated: true };
    return stepEscapeMode("esc", code);
  }
  if (mode === "str") {
    if (code === 0x9c || code === 0x18 || code === 0x1a)
      return { next: "ground", terminated: true };
    if (code === 0x1b) return { next: "str_esc", terminated: false };
    return { next: "str", terminated: false };
  }
  if (code === 0x5c) return { next: "ground", terminated: true };
  return stepEscapeMode("esc", code);
}

function advanceEscapeMode(startMode: EscapeMode, text: string): EscapeMode {
  let mode = startMode;
  if (mode === "ground" && !hasEscapeStart(text)) return "ground";
  for (let i = 0; i < text.length; i += 1) {
    mode = stepEscapeMode(mode, text.charCodeAt(i)).next;
  }
  return mode;
}

function skipSeveredEscapePrefix(
  startMode: EscapeMode,
  text: string,
): { mode: EscapeMode; index: number } {
  let mode = startMode;
  for (let i = 0; i < text.length; i += 1) {
    const code = text.charCodeAt(i);
    if (code === 0x1b && (mode === "csi" || mode === "esc")) {
      return { mode: "ground", index: i };
    }
    const { next } = stepEscapeMode(mode, code);
    mode = next;
    if (mode === "ground") {
      return { mode: "ground", index: i + 1 };
    }
  }
  return { mode, index: text.length };
}

export function scanEscapeState(text: string): EscapeMode {
  return advanceEscapeMode("ground", text);
}

export class Scrollback {
  private chunks: string[] = [];
  private chars = 0;
  private lines = 0;
  private escapeMode: EscapeMode = "ground";
  private escapeLen = 0;
  private escapeOverflowed = false;
  private droppedEndedMode: EscapeMode = "ground";

  constructor(
    readonly maxLines = 5_000,
    readonly maxChars = 8 * 1024 * 1024,
    readonly maxUnfinishedEscapeChars = MAX_UNFINISHED_ESCAPE_CHARS,
  ) {}

  get size(): { chars: number; lines: number } {
    return { chars: this.chars, lines: this.lines };
  }

  append(data: string): void {
    if (!data) return;
    const bounded = this.boundUnfinishedEscapes(data);
    if (!bounded) return;
    this.chunks.push(bounded);
    this.chars += bounded.length;
    this.lines += countNewlines(bounded);
    this.trim();
  }

  toString(): string {
    if (this.chunks.length > 1) this.chunks = [this.chunks.join("")];
    const raw = this.chunks[0] ?? "";
    if (!raw || this.escapeMode === "ground" || this.escapeOverflowed) return raw;
    if (this.maxChars < SYNTHETIC_ST.length) return raw.slice(raw.length - this.maxChars);
    const excess = raw.length + SYNTHETIC_ST.length - this.maxChars;
    if (excess <= 0) return `${raw}${SYNTHETIC_ST}`;
    const modeAfterDrop = advanceEscapeMode("ground", raw.slice(0, excess));
    let tail = raw.slice(excess);
    if (modeAfterDrop !== "ground") {
      const skipped = skipSeveredEscapePrefix(modeAfterDrop, tail);
      tail = tail.slice(skipped.index);
    }
    return `${tail}${SYNTHETIC_ST}`;
  }

  private boundUnfinishedEscapes(data: string): string {
    if (this.escapeMode === "ground" && !hasEscapeStart(data)) return data;
    let out = "";
    let segmentStart = 0;
    let emitting = !this.escapeOverflowed;

    const flushUpTo = (end: number) => {
      if (emitting && end > segmentStart) out += data.slice(segmentStart, end);
      segmentStart = end;
    };

    for (let i = 0; i < data.length; i += 1) {
      const code = data.charCodeAt(i);
      const prevMode = this.escapeMode;
      const { next, terminated } = stepEscapeMode(prevMode, code);

      if (prevMode === "ground") {
        if (next !== "ground") {
          this.escapeMode = next;
          this.escapeLen = 1;
          this.escapeOverflowed = false;
        }
        continue;
      }

      if (terminated) {
        if (this.escapeOverflowed) {
          segmentStart = i + 1;
          emitting = true;
        }
        this.escapeMode = "ground";
        this.escapeLen = 0;
        this.escapeOverflowed = false;
        continue;
      }

      if (next === "esc" && code === 0x1b && (prevMode === "csi" || prevMode === "esc")) {
        if (this.escapeOverflowed) {
          segmentStart = i;
          emitting = true;
        }
        this.escapeMode = "esc";
        this.escapeLen = 1;
        this.escapeOverflowed = false;
        continue;
      }

      this.escapeMode = next;
      this.escapeLen += 1;
      if (!this.escapeOverflowed && this.escapeLen > this.maxUnfinishedEscapeChars) {
        flushUpTo(i);
        out += SYNTHETIC_ST;
        this.escapeOverflowed = true;
        emitting = false;
        segmentStart = i + 1;
      } else if (this.escapeOverflowed) {
        segmentStart = i + 1;
      }
    }

    flushUpTo(data.length);
    return out;
  }

  private trim(): void {
    while (this.chunks.length > 1 && (this.chars > this.maxChars || this.lines > this.maxLines)) {
      const first = this.chunks[0] as string;
      const firstLines = countNewlines(first);
      const charsAfter = this.chars - first.length;
      const linesAfter = this.lines - firstLines;
      if (charsAfter < this.maxChars && linesAfter < this.maxLines) break;
      this.droppedEndedMode = advanceEscapeMode(this.droppedEndedMode, first);
      this.chunks.shift();
      this.chars = charsAfter;
      this.lines = linesAfter;
    }
    if (this.chars > this.maxChars || this.lines > this.maxLines) {
      let first = this.chunks[0] as string;
      if (this.chars > this.maxChars) {
        const cut = this.chars - this.maxChars;
        const dropped = first.slice(0, cut);
        this.droppedEndedMode = advanceEscapeMode(this.droppedEndedMode, dropped);
        this.lines -= countNewlines(dropped);
        first = first.slice(cut);
        this.chars -= cut;
      }
      while (this.lines > this.maxLines) {
        const nl = first.indexOf("\n");
        if (nl === -1) break;
        const dropped = first.slice(0, nl + 1);
        this.droppedEndedMode = advanceEscapeMode(this.droppedEndedMode, dropped);
        first = first.slice(nl + 1);
        this.chars -= nl + 1;
        this.lines -= 1;
      }
      this.chunks[0] = first;
    }
    this.stripSeveredHeadEscape();
  }

  private stripSeveredHeadEscape(): void {
    while (this.droppedEndedMode !== "ground" && this.chunks.length > 0) {
      const first = this.chunks[0] as string;
      const skipped = skipSeveredEscapePrefix(this.droppedEndedMode, first);
      if (skipped.index > 0) {
        const dropped = first.slice(0, skipped.index);
        this.lines -= countNewlines(dropped);
        this.chars -= skipped.index;
        const rest = first.slice(skipped.index);
        if (rest.length === 0) this.chunks.shift();
        else this.chunks[0] = rest;
      } else if (first.length === 0) {
        this.chunks.shift();
      } else if (skipped.mode === this.droppedEndedMode) {
        break;
      }
      this.droppedEndedMode = skipped.mode;
    }
  }
}
