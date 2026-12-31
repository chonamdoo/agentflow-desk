import { type APIRequestContext, type BrowserContext, expect, type Page } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./claude-discovery";
import { startE2eServer } from "./server";

type FakeSegment = {
  isFinal: boolean;
  transcript: string;
};

type FakeRecognitionSnapshot = {
  started: boolean;
  stopped: boolean;
  aborted: boolean;
  hasLiveOnResult: boolean;
  hasLiveOnEnd: boolean;
};

type FakeVoiceHarness = {
  count(): number;
  state(index?: number): FakeRecognitionSnapshot | null;
  emitResult(segments: FakeSegment[], index?: number): void;
  emitError(error: string, index?: number): void;
  emitEnd(index?: number): void;
  emitLateResult(segments: FakeSegment[], index: number): void;
  emitLateEnd(index: number): void;
};

type SyntheticMicHarness = {
  setMode(mode: "allow" | "deny"): void;
  feedSpeech(speechMs?: number, quietMs?: number): void;
  stats(): {
    getUserMediaCalls: number;
    trackStops: number;
    activeCaptures: number;
  };
};

declare global {
  interface Window {
    __voice2298?: FakeVoiceHarness;
    __syntheticMic4751?: SyntheticMicHarness;
  }
}

export const CANCEL_LABEL = /받아쓰기 취소|Cancel dictation/;
export const STOP_LABEL = /녹음 정지 후 초안에 넣기|Stop dictation/;

function installFakeSpeechRecognition() {
  try {
    window.localStorage.removeItem("codeden.voice.browserSttUnavailable");
  } catch {
    undefined;
  }

  type ResultEvent = {
    resultIndex: number;
    results: Record<number, { isFinal: boolean; 0: { transcript: string } }> & { length: number };
  };

  type InstanceRecord = {
    instance: FakeSpeechRecognition;
    started: boolean;
    stopped: boolean;
    aborted: boolean;
    savedOnResult: ((event: ResultEvent) => void) | null;
    savedOnEnd: (() => void) | null;
  };

  const records: InstanceRecord[] = [];

  class FakeSpeechRecognition {
    lang = "";
    continuous = false;
    interimResults = false;
    onresult: ((event: ResultEvent) => void) | null = null;
    onerror: ((event: { error: string }) => void) | null = null;
    onend: (() => void) | null = null;
    private readonly record: InstanceRecord;

    constructor() {
      this.record = {
        instance: this,
        started: false,
        stopped: false,
        aborted: false,
        savedOnResult: null,
        savedOnEnd: null,
      };
      records.push(this.record);
    }

    start() {
      this.record.started = true;
      this.record.savedOnResult = this.onresult;
      this.record.savedOnEnd = this.onend;
    }

    stop() {
      this.record.stopped = true;
    }

    abort() {
      this.record.aborted = true;
    }
  }

  const toResultEvent = (segments: FakeSegment[]): ResultEvent => {
    const results: Record<number, { isFinal: boolean; 0: { transcript: string } }> & {
      length: number;
    } = { length: segments.length };
    segments.forEach((segment, idx) => {
      results[idx] = { isFinal: segment.isFinal, 0: { transcript: segment.transcript } };
    });
    return { resultIndex: 0, results };
  };

  const resolveRecord = (index?: number) => (index === undefined ? records.at(-1) : records[index]);

  window.__voice2298 = {
    count() {
      return records.length;
    },
    state(index?: number) {
      const rec = resolveRecord(index);
      if (!rec) return null;
      return {
        started: rec.started,
        stopped: rec.stopped,
        aborted: rec.aborted,
        hasLiveOnResult: rec.instance.onresult !== null,
        hasLiveOnEnd: rec.instance.onend !== null,
      };
    },
    emitResult(segments: FakeSegment[], index?: number) {
      const rec = resolveRecord(index);
      rec?.instance.onresult?.(toResultEvent(segments));
    },
    emitError(error: string, index?: number) {
      const rec = resolveRecord(index);
      rec?.instance.onerror?.({ error });
    },
    emitEnd(index?: number) {
      const rec = resolveRecord(index);
      rec?.instance.onend?.();
    },
    emitLateResult(segments: FakeSegment[], index: number) {
      const rec = records[index];
      rec?.savedOnResult?.(toResultEvent(segments));
    },
    emitLateEnd(index: number) {
      const rec = records[index];
      rec?.savedOnEnd?.();
    },
  };

  const target = window as unknown as {
    SpeechRecognition?: typeof FakeSpeechRecognition;
    webkitSpeechRecognition?: typeof FakeSpeechRecognition;
  };
  target.SpeechRecognition = FakeSpeechRecognition;
  target.webkitSpeechRecognition = FakeSpeechRecognition;
}

export async function addFakeSpeechRecognition(target: Page | BrowserContext) {
  await target.addInitScript(installFakeSpeechRecognition);
}

function installSyntheticMic() {
  let mode: "allow" | "deny" = "allow";
  let getUserMediaCalls = 0;
  let trackStops = 0;
  const activeProcessors = new Set<{
    onaudioprocess:
      | ((event: { inputBuffer: { getChannelData(ch: number): Float32Array } }) => void)
      | null;
  }>();

  class FakeAudioContext {
    sampleRate = 16_000;
    state = "running";
    destination = {};
    resume() {
      return Promise.resolve();
    }
    close() {
      return Promise.resolve();
    }
    createMediaStreamSource() {
      return {
        connect() {},
        disconnect() {},
      };
    }
    createScriptProcessor() {
      const node = {
        onaudioprocess: null as
          | ((event: { inputBuffer: { getChannelData(ch: number): Float32Array } }) => void)
          | null,
        connect() {
          activeProcessors.add(node);
        },
        disconnect() {
          activeProcessors.delete(node);
        },
      };
      return node;
    }
  }

  const fakeMediaDevices = {
    async getUserMedia() {
      getUserMediaCalls += 1;
      if (mode === "deny") {
        throw new DOMException("Permission denied", "NotAllowedError");
      }
      const track = {
        stop() {
          trackStops += 1;
        },
      };
      return {
        getTracks() {
          return [track];
        },
      };
    },
  };

  Object.defineProperty(navigator, "mediaDevices", {
    configurable: true,
    value: fakeMediaDevices,
  });

  const target = window as unknown as {
    AudioContext?: typeof FakeAudioContext;
    webkitAudioContext?: typeof FakeAudioContext;
  };
  target.AudioContext = FakeAudioContext;
  target.webkitAudioContext = FakeAudioContext;

  window.__syntheticMic4751 = {
    setMode(next) {
      mode = next;
    },
    feedSpeech(speechMs = 800, quietMs = 1000) {
      const rate = 16_000;
      const speechLen = Math.round((rate * speechMs) / 1000);
      const quietLen = Math.round((rate * quietMs) / 1000);
      const pcm = new Float32Array(speechLen + quietLen);
      for (let i = 0; i < speechLen; i += 1) {
        pcm[i] = 0.3 * Math.sin((2 * Math.PI * 220 * i) / rate);
      }
      for (let i = 0; i < quietLen; i += 1) {
        pcm[speechLen + i] = 0.001 * Math.sin((2 * Math.PI * 50 * i) / rate);
      }
      const chunkSize = 2048;
      for (const proc of activeProcessors) {
        for (let offset = 0; offset < pcm.length; offset += chunkSize) {
          const chunk = pcm.subarray(offset, Math.min(offset + chunkSize, pcm.length));
          proc.onaudioprocess?.({
            inputBuffer: {
              getChannelData: () => chunk,
            },
          });
        }
      }
    },
    stats() {
      return {
        getUserMediaCalls,
        trackStops,
        activeCaptures: activeProcessors.size,
      };
    },
  };
}

export async function addSyntheticMic(target: Page | BrowserContext) {
  await target.addInitScript(installSyntheticMic);
}

export interface SttRequestRecord {
  pathname: string;
  query: string;
  contentType: string;
  bodyBytes: number;
  startsWithRiffWave: boolean;
  bodyUtf8: string;
}

export interface MessagePostRecord {
  pathname: string;
  body: Record<string, unknown> | null;
}

export interface VoiceNetworkLedger {
  stt: SttRequestRecord[];
  abortedStt: string[];
  messages: MessagePostRecord[];
  cleanup: string[];
  attachmentUploads: string[];
  otherWrites: string[];
  external: string[];
}

export function inspectWavBody(buf: Buffer | null): {
  bodyBytes: number;
  startsWithRiffWave: boolean;
  bodyUtf8: string;
} {
  const riff =
    buf !== null &&
    buf.length >= 12 &&
    buf.subarray(0, 4).toString("ascii") === "RIFF" &&
    buf.subarray(8, 12).toString("ascii") === "WAVE";
  return {
    bodyBytes: buf?.length ?? 0,
    startsWithRiffWave: riff,
    bodyUtf8: buf ? buf.toString("utf8") : "",
  };
}

export function trackVoiceNetwork(page: Page, serverUrl: string): VoiceNetworkLedger {
  const serverOrigin = new URL(serverUrl).origin;
  const ledger: VoiceNetworkLedger = {
    stt: [],
    abortedStt: [],
    messages: [],
    cleanup: [],
    attachmentUploads: [],
    otherWrites: [],
    external: [],
  };

  page.on("request", (req) => {
    const rawUrl = req.url();
    if (rawUrl.startsWith("data:") || rawUrl.startsWith("blob:")) return;
    const parsed = new URL(rawUrl);
    if (parsed.origin !== serverOrigin) {
      ledger.external.push(`${req.method()} ${rawUrl}`);
      return;
    }
    const method = req.method();
    if (method === "GET" || method === "HEAD") return;
    const pathname = parsed.pathname;
    if (pathname === "/api/stt") {
      const inspected = inspectWavBody(req.postDataBuffer());
      ledger.stt.push({
        pathname,
        query: parsed.search,
        contentType: req.headers()["content-type"] ?? "",
        ...inspected,
      });
      return;
    }
    if (/^\/api\/(bots\/.+|sessions\/[^/]+)\/messages$/.test(pathname)) {
      let body: Record<string, unknown> | null = null;
      try {
        const text = req.postData();
        body = text ? (JSON.parse(text) as Record<string, unknown>) : null;
      } catch {
        body = null;
      }
      ledger.messages.push({ pathname, body });
      return;
    }
    if (pathname === "/api/speech-summary" || pathname.includes("summary")) {
      ledger.cleanup.push(`${method} ${pathname}`);
      return;
    }
    if (pathname.includes("attachment") || pathname.includes("upload")) {
      ledger.attachmentUploads.push(`${method} ${pathname}`);
      return;
    }
    ledger.otherWrites.push(`${method} ${pathname}`);
  });

  page.on("requestfailed", (req) => {
    const parsed = new URL(req.url());
    if (parsed.origin === serverOrigin && parsed.pathname === "/api/stt") {
      ledger.abortedStt.push(req.failure()?.errorText ?? "failed");
    }
  });

  return ledger;
}

export async function setupVoiceWorkspace(request: APIRequestContext) {
  const server = await startE2eServer({
    env: (base, env) => withClaudeDiscovery(base, env),
  });
  const api = async <T = unknown>(method: string, path: string, data?: object): Promise<T> => {
    const response = await request.fetch(`${server.url}/api${path}`, {
      method,
      headers: { authorization: `Bearer ${server.token}` },
      data,
    });
    const text = await response.text();
    expect(response.ok(), `${method} ${path} ${response.status()}: ${text}`).toBe(true);
    return (text ? JSON.parse(text) : null) as T;
  };

  await api("POST", "/setup/complete", {});
  await api("PATCH", "/settings", {
    providers: {
      allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
    },
    voice: {
      dictation: {
        engine: "browser",
      },
    },
  });

  for (const botId of ["alpha-voice", "beta-voice"]) {
    await api("POST", "/bots", {
      botId,
      slug: botId,
      displayName: botId,
      role: "writer",
      agentHarness: "claude",
      model: discoveredModel,
      instructionsMd: "Answer briefly.",
    });
  }

  await api("POST", "/bots/rooms", {
    roomId: "voice-room",
    name: "음성 검증 방",
    mode: "coordinator",
    coordinatorBotId: "alpha-voice",
    members: ["alpha-voice", "beta-voice"],
  });

  return server;
}

export function trackMessagePosts(page: Page) {
  const posts: string[] = [];
  page.on("request", (req) => {
    if (req.method() !== "POST") return;
    const pathname = new URL(req.url()).pathname;
    if (/\/api\/bots\/.+\/messages$/.test(pathname)) {
      posts.push(pathname);
    }
  });
  return posts;
}
