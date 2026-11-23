import type { SessionOptions } from "@codeden/contracts";
import { FakeProvider, type ProviderSession } from "@codeden/providers";
import { describe, expect, it, vi } from "vitest";
import WebSocket from "ws";
import { TestServer } from "./helpers";
import { useRunnerTakeoverFixture } from "./runner-takeover-fixture";

const fixture = useRunnerTakeoverFixture();

describe("rejecting sessions and connections while runner closes", () => {
  it("reports shutdown health and immediately rejects new WebSockets and session creation during close()", async () => {
    const { home } = fixture;
    const closeGate = Promise.withResolvers<void>();
    const opened = Promise.withResolvers<void>();
    class BlockingClose extends FakeProvider {
      override async openSession(opts: SessionOptions): Promise<ProviderSession> {
        const session = await super.openSession(opts);
        return Object.assign(session, {
          close: async () => {
            opened.resolve();
            await closeGate.promise;
          },
        });
      }
    }
    const runner = await fixture.startRunner({
      home,
      adapters: [new BlockingClose()],
      closeGraceMs: 5_000,
    });
    const server = await TestServer.attach(runner);
    await server.request({
      name: "session.start",
      sessionId: "s-closing",
      providerId: "fake",
      options: {
        sessionId: "s-closing",
        role: "agent",
        cwd: home,
        autonomy: "auto",
        mcpServers: [],
        additionalDirectories: [],
        planMode: false,
      },
    });

    const activeRunner = runner;
    const closePromise = activeRunner.close();
    await opened.promise;

    const health = await fetch(`http://127.0.0.1:${activeRunner.port}/health`, {
      headers: { authorization: `Bearer ${activeRunner.token}` },
    });
    expect(health.status).toBe(200);
    expect(await health.json()).toMatchObject({ ok: false, shuttingDown: true });

    await expect(
      new Promise<void>((resolve, reject) => {
        const ws = new WebSocket(`ws://127.0.0.1:${activeRunner.port}/runner`, {
          headers: { authorization: `Bearer ${activeRunner.token}` },
        });
        ws.once("open", () => {
          ws.close();
          resolve();
        });
        ws.once("unexpected-response", (_req, res) => reject(new Error(`HTTP ${res.statusCode}`)));
        ws.once("error", reject);
      }),
    ).rejects.toThrow();

    await expect(
      server.request({
        name: "session.start",
        sessionId: "s-late",
        providerId: "fake",
        options: {
          sessionId: "s-late",
          role: "agent",
          cwd: home,
          autonomy: "auto",
          mcpServers: [],
          additionalDirectories: [],
          planMode: false,
        },
      }),
    ).rejects.toThrow(/draining/i);

    await expect(
      server.request({
        name: "workspace.prepare",
        sessionId: "s-late",
        repoPath: home,
        strategy: "repo_root",
        setupCommands: [],
      }),
    ).rejects.toThrow(/draining/i);

    closeGate.resolve();
    await closePromise;
    fixture.runner = undefined;
    await server.close();
  });

  it("closes and rejects an in-flight session.start when runner.close() starts mid-open", async () => {
    const { home } = fixture;
    const enterOpen = Promise.withResolvers<void>();
    const finishOpen = Promise.withResolvers<void>();
    const providerClosed = vi.fn(async () => {});
    class SlowOpen extends FakeProvider {
      override async openSession(opts: SessionOptions): Promise<ProviderSession> {
        enterOpen.resolve();
        await finishOpen.promise;
        const session = await super.openSession(opts);
        return Object.assign(session, { close: providerClosed });
      }
    }
    const runner = await fixture.startRunner({
      home,
      adapters: [new SlowOpen()],
      closeGraceMs: 5_000,
    });
    const server = await TestServer.attach(runner);
    const startPromise = server.request({
      name: "session.start",
      sessionId: "s-inflight",
      providerId: "fake",
      options: {
        sessionId: "s-inflight",
        role: "agent",
        cwd: home,
        autonomy: "auto",
        mcpServers: [],
        additionalDirectories: [],
        planMode: false,
      },
    });
    await enterOpen.promise;
    const closePromise = runner.close();
    finishOpen.resolve();
    await expect(startPromise).rejects.toThrow(/draining/i);
    await closePromise;
    expect(providerClosed).toHaveBeenCalledOnce();
    fixture.runner = undefined;
    await server.close();
  });

  it("rejects in-flight and new session starts immediately when runner.shutdown is accepted", async () => {
    const { home } = fixture;
    const shutdown = Promise.withResolvers<void>();
    const enterOpen = Promise.withResolvers<void>();
    const finishOpen = Promise.withResolvers<void>();
    const enterClose = Promise.withResolvers<void>();
    const finishClose = Promise.withResolvers<void>();
    class SlowOpen extends FakeProvider {
      override async openSession(opts: SessionOptions): Promise<ProviderSession> {
        enterOpen.resolve();
        await finishOpen.promise;
        const session = await super.openSession(opts);
        return Object.assign(session, {
          close: async () => {
            enterClose.resolve();
            await finishClose.promise;
          },
        });
      }
    }
    const runner = await fixture.startRunner({
      home,
      adapters: [new SlowOpen()],
      onShutdown: () => shutdown.resolve(),
    });
    const activeRunner = runner;
    const server = await TestServer.attach(activeRunner);
    const options: SessionOptions = {
      sessionId: "s-before-shutdown",
      role: "agent",
      cwd: home,
      autonomy: "auto",
      mcpServers: [],
      additionalDirectories: [],
      planMode: false,
    };
    const start = server.request({
      name: "session.start",
      sessionId: options.sessionId,
      providerId: "fake",
      options,
    });
    const result = start.then(
      () => "ready",
      (error: unknown) => error,
    );
    try {
      await enterOpen.promise;
      await server.request({ name: "runner.shutdown" });
      finishOpen.resolve();
      const opened = await Promise.race([enterClose.promise.then(() => "closing"), result]);
      expect(opened).toBe("closing");
      const health = await fetch(`http://127.0.0.1:${activeRunner.port}/health`, {
        headers: { authorization: `Bearer ${activeRunner.token}` },
      });
      expect(health.status).toBe(200);
      expect(await health.json()).toMatchObject({ ok: false, shuttingDown: true });
      await expect(
        server.request({
          name: "session.start",
          sessionId: "s-after-shutdown",
          providerId: "fake",
          options: { ...options, sessionId: "s-after-shutdown" },
        }),
      ).rejects.toThrow(/draining/i);
      finishClose.resolve();
      await expect(result).resolves.toMatchObject({ code: "draining" });
      await shutdown.promise;
      expect(
        server
          .events()
          .some(({ event }) => event.kind === "session.process" && event.state === "ready"),
      ).toBe(false);
    } finally {
      finishOpen.resolve();
      finishClose.resolve();
      await server.close();
    }
  });
});
