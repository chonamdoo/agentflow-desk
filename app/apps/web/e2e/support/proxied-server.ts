import {
  type LoopbackProxy,
  type ProxyHttpContext,
  type ProxyHttpHook,
  type ProxyUpgradeHook,
  type ServerMessageHook,
  startLoopbackProxy,
} from "./loopback-proxy";
import { type E2eServer, startE2eServer } from "./server";

type PathMatch = string | RegExp;

interface PageRule {
  match: PathMatch;
  hook: ProxyHttpHook;
  left: number;
}

export interface PageTraffic {
  readonly proxy: LoopbackProxy;
  onPageRequest(match: PathMatch, hook: ProxyHttpHook, options?: { times?: number }): () => void;
}

export interface ProxiedServer extends E2eServer, PageTraffic {
  directUrl: string;
}

export const LOST_CONNECTION = { destroy: true } as const;

const matches = (match: PathMatch, pathname: string) =>
  typeof match === "string" ? match === pathname : match.test(pathname);

const fromPage = (ctx: ProxyHttpContext) => ctx.headers["sec-fetch-mode"] !== undefined;

async function failTestOnAssertion(hook: ProxyHttpHook, ctx: ProxyHttpContext) {
  try {
    return await hook(ctx);
  } catch (error) {
    if (error instanceof Error && "matcherResult" in error)
      queueMicrotask(() => {
        throw error;
      });
    throw error;
  }
}

export async function proxyPageTraffic(
  target: string | (() => string),
  hooks: { onServerMessage?: ServerMessageHook; onUpgrade?: ProxyUpgradeHook } = {},
): Promise<PageTraffic> {
  const rules = new Set<PageRule>();
  const proxy = await startLoopbackProxy({
    target,
    keepAlive: false,
    ...hooks,
    onRequest: (ctx) => {
      if (!fromPage(ctx)) return undefined;
      const rule = [...rules]
        .reverse()
        .find((entry) => entry.left > 0 && matches(entry.match, ctx.pathname));
      if (!rule) return undefined;
      rule.left -= 1;
      return failTestOnAssertion(rule.hook, ctx);
    },
  });
  return {
    proxy,
    onPageRequest(match, hook, { times = Number.POSITIVE_INFINITY } = {}) {
      const rule = { match, hook, left: times };
      rules.add(rule);
      return () => {
        rules.delete(rule);
      };
    },
  };
}

export async function proxyServer(
  server: E2eServer,
  onServerMessage?: ServerMessageHook,
): Promise<ProxiedServer> {
  const traffic = await proxyPageTraffic(() => server.url, { onServerMessage });
  const proxied: ProxiedServer = {
    ...server,
    ...traffic,
    url: traffic.proxy.url,
    launchUrl: traffic.proxy.rewriteUrl(server.launchUrl),
    directUrl: server.url,
    restart: async () => {
      await server.restart();
      proxied.token = server.token;
      proxied.launchUrl = traffic.proxy.rewriteUrl(server.launchUrl);
      proxied.directUrl = server.url;
    },
    stop: async () => {
      await traffic.proxy.close();
      await server.stop();
    },
  };
  return proxied;
}

export async function startProxiedServer(
  options?: Parameters<typeof startE2eServer>[0],
  onServerMessage?: ServerMessageHook,
): Promise<ProxiedServer> {
  return proxyServer(await startE2eServer(options), onServerMessage);
}
