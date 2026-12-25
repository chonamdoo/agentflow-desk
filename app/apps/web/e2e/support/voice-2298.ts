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
  emitEnd(index?: number): void;
  emitLateResult(segments: FakeSegment[], index: number): void;
  emitLateEnd(index: number): void;
};

declare global {
  interface Window {
    __voice2298?: FakeVoiceHarness;
  }
}

export const CANCEL_LABEL = /받아쓰기 취소|Cancel dictation/;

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
