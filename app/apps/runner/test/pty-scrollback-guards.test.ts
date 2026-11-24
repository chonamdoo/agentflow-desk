import { describe, expect, it } from "vitest";
import {
  MAX_UNFINISHED_ESCAPE_CHARS,
  Scrollback,
  SYNTHETIC_ST,
  scanEscapeState,
} from "../src/pty/scrollback";

function mulberry32(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

describe("T3-P1-4 PTY Scrollback escape-sequence boundary guards", () => {
  it("defaults unfinished escape cap to 512 KiB and closes trailing unfinished CSI/OSC/DCS with synthetic ST", () => {
    expect(MAX_UNFINISHED_ESCAPE_CHARS).toBe(512 * 1024);

    for (const unfinished of [
      "hello \x1b]0;unfinished title",
      "hello \x1bPunfinished-dcs-payload",
      "hello \x1b[38;2;255;0",
    ]) {
      const sb = new Scrollback(100, 1024);
      sb.append(unfinished);
      const snap = sb.toString();
      expect(snap.endsWith(SYNTHETIC_ST)).toBe(true);
      expect(scanEscapeState(snap)).toBe("ground");
      expect(snap.length).toBeLessThanOrEqual(1024);
    }
  });

  it("caps runaway unfinished CSI/OSC/DCS sequences, emits synthetic ST, and recovers normal text afterwards", () => {
    const sb = new Scrollback(100, 4096, 64);
    sb.append("before ");
    sb.append(`\x1b]0;${"A".repeat(200)}\x07`);
    sb.append(" after-osc ");
    sb.append(`\x1bP${"B".repeat(200)}\x1b\\`);
    sb.append(" after-dcs ");
    sb.append(`\x1b[${"1;".repeat(80)}m`);
    sb.append(" after-csi");

    const snap = sb.toString();
    expect(snap).toContain("before ");
    expect(snap).toContain(" after-osc ");
    expect(snap).toContain(" after-dcs ");
    expect(snap).toContain(" after-csi");
    expect(snap).toContain(SYNTHETIC_ST);
    expect(snap.length).toBeLessThan(350);
    expect(scanEscapeState(snap)).toBe("ground");
  });

  it("drops severed head escape fragments when trimming across single-chunk and multi-chunk boundaries", () => {
    const sb = new Scrollback(100, 24);
    sb.append("\x1b]0;very-long-window-title-here\x07VISIBLE");
    const snap = sb.toString();
    expect(snap).toBe("VISIBLE");
    expect(scanEscapeState(snap)).toBe("ground");

    const multi = new Scrollback(100, 16);
    multi.append("\x1bPfirst-part-");
    multi.append("second-part-\x1b\\OK-TAIL");
    const multiSnap = multi.toString();
    expect(multiSnap).toBe("OK-TAIL");
    expect(scanEscapeState(multiSnap)).toBe("ground");
  });

  it("fuzz: always produces ground-state output within maxChars across arbitrary split escape sequences", () => {
    const rand = mulberry32(0x5eed1234);
    const fragments = [
      "plain text\n",
      "ok ",
      "\x1b[31mred\x1b[0m",
      "\x1b]0;title\x07",
      "\x1bP1$r0 m\x1b\\",
      "\x1b]52;c;",
      "\x1bP",
      "\x1b[38;5;",
      "x".repeat(40),
      "\x07",
      "\x1b\\",
      "m",
      "\x9dosc-c1\x9c",
      "\x9b1;32m",
    ];

    for (let trial = 0; trial < 200; trial += 1) {
      const maxChars = 32 + Math.floor(rand() * 128);
      const maxEsc = 16 + Math.floor(rand() * 64);
      const sb = new Scrollback(50, maxChars, maxEsc);
      const steps = 10 + Math.floor(rand() * 25);
      for (let s = 0; s < steps; s += 1) {
        const piece = fragments[Math.floor(rand() * fragments.length)] ?? "";
        sb.append(piece);
        const snap = sb.toString();
        expect(snap.length).toBeLessThanOrEqual(maxChars);
        expect(scanEscapeState(snap)).toBe("ground");
      }
    }
  });

  it("terminates cleanly without infinite loop when maxLines=0 or maxChars=0 with unterminated escapes", () => {
    for (const [maxLines, maxChars] of [
      [0, 1024],
      [100, 0],
      [0, 0],
    ] as const) {
      const sb = new Scrollback(maxLines, maxChars);
      sb.append("\x1b]0;unterminated-osc\n");
      sb.append("\x1bPunterminated-dcs\n");
      sb.append("\x1b[38;2;255;0\n");
      const snap = sb.toString();
      expect(snap.length).toBeLessThanOrEqual(maxChars);
      expect(scanEscapeState(snap)).toBe("ground");
    }
  });
});
