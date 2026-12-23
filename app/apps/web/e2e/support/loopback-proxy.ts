import {
  createServer as createHttpServer,
  request as httpRequest,
  type IncomingHttpHeaders,
  type IncomingMessage,
  type OutgoingHttpHeaders,
  type ServerResponse,
} from "node:http";
import { type AddressInfo, connect as netConnect, type Socket } from "node:net";

export type ProxyBody = string | Buffer | Uint8Array;

export interface ProxyReply {
  status: number;
  headers?: OutgoingHttpHeaders | IncomingHttpHeaders;
  body?: ProxyBody;
  json?: unknown;
}

export interface ProxyDestroy {
  destroy: true;
}

export type ProxyResult = ProxyReply | ProxyDestroy | undefined;

export interface UpstreamResponse {
  status: number;
  headers: IncomingHttpHeaders;
  body: Buffer;
  text(): string;
  json<T = unknown>(): T;
}

export interface ProxyHttpContext {
  readonly method: string;
  readonly url: string;
  readonly pathname: string;
  readonly searchParams: URLSearchParams;
  readonly headers: IncomingHttpHeaders;
  readBody(): Promise<Buffer>;
  readJson<T = unknown>(): Promise<T>;
  forward(): Promise<UpstreamResponse>;
}

export type ProxyHttpHook = (ctx: ProxyHttpContext) => ProxyResult | Promise<ProxyResult>;

export interface ProxyUpgradeContext {
  readonly url: string;
  readonly pathname: string;
  readonly headers: IncomingHttpHeaders;
}

export interface ProxyUpgradeRefusal {
  status: number;
  reason?: string;
}

export type ProxyUpgradeHook = (
  ctx: ProxyUpgradeContext,
) => ProxyUpgradeRefusal | undefined | Promise<ProxyUpgradeRefusal | undefined>;

export interface ProxyWebSocket {
  readonly serial: number;
  readonly pathname: string;
  close(code?: number, reason?: string): void;
  destroy(): void;
}

export interface WebSocketCloseOptions {
  code?: number;
  reason?: string;
  match?: (pathname: string) => boolean;
}

export interface ServerMessageContext {
  readonly text: string;
  send(text: string): void;
}

export type ServerMessageHook = (ctx: ServerMessageContext) => "drop" | undefined;

export interface LoopbackProxyOptions {
  target: string | (() => string);
  preserveHost?: boolean;
  keepAlive?: boolean;
  onRequest?: ProxyHttpHook;
  onUpgrade?: ProxyUpgradeHook;
  onServerMessage?: ServerMessageHook;
}

export interface LoopbackProxy {
  readonly url: string;
  readonly origin: string;
  rewriteUrl(url: string): string;
  webSockets(match?: (pathname: string) => boolean): ProxyWebSocket[];
  closeWebSockets(options?: WebSocketCloseOptions): number;
  destroyWebSockets(match?: (pathname: string) => boolean): number;
  close(): Promise<void>;
}

const BUFFERED_DROP_HEADERS = ["transfer-encoding", "content-encoding", "content-length", "etag"];

function wsCloseFrame(code: number, reason: string): Buffer {
  const reasonBytes = Buffer.from(reason, "utf8").subarray(0, 123);
  const payload = Buffer.alloc(2 + reasonBytes.length);
  payload.writeUInt16BE(code, 0);
  reasonBytes.copy(payload, 2);
  return Buffer.concat([Buffer.from([0x88, payload.length]), payload]);
}

function wsTextFrame(text: string): Buffer {
  const payload = Buffer.from(text, "utf8");
  const size = payload.length;
  const header = Buffer.alloc(size < 126 ? 2 : size < 65_536 ? 4 : 10);
  header[0] = 0x81;
  if (size < 126) header[1] = size;
  else if (size < 65_536) {
    header[1] = 126;
    header.writeUInt16BE(size, 2);
  } else {
    header[1] = 127;
    header.writeBigUInt64BE(BigInt(size), 2);
  }
  return Buffer.concat([header, payload]);
}

function serverFrameAt(buffer: Buffer) {
  const first = buffer[0];
  const second = buffer[1];
  if (first === undefined || second === undefined) return null;
  const short = second & 0x7f;
  const start = short === 126 ? 4 : short === 127 ? 10 : 2;
  if (buffer.length < start) return null;
  const size =
    short === 126
      ? buffer.readUInt16BE(2)
      : short === 127
        ? Number(buffer.readBigUInt64BE(2))
        : short;
  if (buffer.length < start + size) return null;
  return {
    final: (first & 0x80) !== 0,
    opcode: first & 0x0f,
    payload: buffer.subarray(start, start + size),
    end: start + size,
  };
}

function pipeServerMessages(upstream: Socket, client: Socket, hook: ServerMessageHook) {
  let buffered: Buffer = Buffer.alloc(0);
  let upgraded = false;
  let raw: Buffer[] = [];
  let text: Buffer[] = [];
  const send = (message: string) => {
    if (!client.writableEnded) client.write(wsTextFrame(message));
  };
  const relay = (chunk: Buffer) => {
    if (client.writableEnded) return;
    buffered = Buffer.concat([buffered, chunk]);
    if (!upgraded) {
      const end = buffered.indexOf("\r\n\r\n");
      if (end < 0) return;
      if (buffered.subarray(0, 12).toString("latin1") !== "HTTP/1.1 101") {
        upstream.off("data", relay);
        client.write(buffered);
        upstream.pipe(client);
        return;
      }
      client.write(buffered.subarray(0, end + 4));
      buffered = buffered.subarray(end + 4);
      upgraded = true;
    }
    for (let frame = serverFrameAt(buffered); frame; frame = serverFrameAt(buffered)) {
      const bytes = buffered.subarray(0, frame.end);
      buffered = buffered.subarray(frame.end);
      if (frame.opcode !== 1 && !(frame.opcode === 0 && raw.length > 0)) {
        client.write(bytes);
        continue;
      }
      raw.push(bytes);
      text.push(frame.payload);
      if (!frame.final) continue;
      const kept = hook({ text: Buffer.concat(text).toString("utf8"), send }) !== "drop";
      if (kept) client.write(Buffer.concat(raw));
      raw = [];
      text = [];
    }
  };
  upstream.on("data", relay);
  upstream.on("end", () => client.end());
}

function isDestroy(result: ProxyResult): result is ProxyDestroy {
  return result !== undefined && "destroy" in result && result.destroy === true;
}

function statusText(status: number): string {
  const known: Record<number, string> = {
    400: "Bad Request",
    403: "Forbidden",
    404: "Not Found",
    409: "Conflict",
    500: "Internal Server Error",
    502: "Bad Gateway",
    503: "Service Unavailable",
  };
  return known[status] ?? "Error";
}

export async function startLoopbackProxy(options: LoopbackProxyOptions): Promise<LoopbackProxy> {
  const targetUrl = () =>
    new URL(typeof options.target === "function" ? options.target() : options.target);
  const sockets = new Set<Socket>();
  const pairs = new Set<{
    serial: number;
    pathname: string;
    client: Socket;
    upstream: Socket;
    closing: boolean;
  }>();
  let serial = 0;
  let proxyHost = "";

  const forwardHeaders = (raw: IncomingHttpHeaders, upstreamHost: string): IncomingHttpHeaders => {
    if (options.preserveHost) return { ...raw };
    const next: IncomingHttpHeaders = { ...raw, host: upstreamHost };
    if (typeof next.origin === "string" && proxyHost) {
      next.origin = next.origin.replaceAll(proxyHost, upstreamHost);
    }
    if (typeof next.referer === "string" && proxyHost) {
      next.referer = next.referer.replaceAll(proxyHost, upstreamHost);
    }
    return next;
  };

  const backHeaders = (
    raw: IncomingHttpHeaders | OutgoingHttpHeaders,
    upstream: URL,
  ): OutgoingHttpHeaders => {
    const next: OutgoingHttpHeaders = { ...raw };
    if (typeof next.location === "string" && proxyHost) {
      next.location = next.location.replaceAll(upstream.host, proxyHost);
    }
    const cookies = next["set-cookie"];
    if (Array.isArray(cookies)) {
      next["set-cookie"] = cookies.map((cookie) =>
        cookie
          .split(";")
          .filter((part) => !/^\s*domain=/i.test(part))
          .join(";"),
      );
    }
    if (options.keepAlive === false) {
      delete next["keep-alive"];
      next.connection = "close";
    }
    return next;
  };

  const writeReply = (clientRes: ServerResponse, reply: ProxyReply, upstream: URL) => {
    const body =
      reply.json !== undefined
        ? Buffer.from(JSON.stringify(reply.json), "utf8")
        : Buffer.from(reply.body ?? "");
    const headers = backHeaders(reply.headers ?? {}, upstream);
    for (const name of BUFFERED_DROP_HEADERS) delete headers[name];
    if (reply.json !== undefined) headers["content-type"] = "application/json";
    headers["content-length"] = String(body.length);
    clientRes.writeHead(reply.status, headers);
    clientRes.end(body);
  };

  const handle = async (clientReq: IncomingMessage, clientRes: ServerResponse) => {
    const upstream = targetUrl();
    const reqUrl = clientReq.url ?? "/";
    const parsed = new URL(reqUrl, upstream.origin);
    const headers = forwardHeaders(clientReq.headers, upstream.host);
    let bodyPromise: Promise<Buffer> | undefined;
    const readBody = () => {
      bodyPromise ??= new Promise<Buffer>((resolve, reject) => {
        const chunks: Buffer[] = [];
        clientReq.on("data", (chunk: Buffer) => chunks.push(chunk));
        clientReq.on("end", () => resolve(Buffer.concat(chunks)));
        clientReq.on("error", reject);
      });
      return bodyPromise;
    };
    const send = (buffered: boolean, onResponse: (upRes: IncomingMessage) => void) =>
      readBody().then(
        (body) =>
          new Promise<void>((resolve, reject) => {
            const outHeaders: IncomingHttpHeaders = { ...headers };
            if (buffered) {
              outHeaders["accept-encoding"] = "identity";
              delete outHeaders["if-none-match"];
              delete outHeaders["if-modified-since"];
              delete outHeaders.range;
            }
            delete outHeaders["transfer-encoding"];
            outHeaders["content-length"] = String(body.length);
            const upReq = httpRequest(
              {
                hostname: upstream.hostname,
                port: Number(upstream.port),
                method: clientReq.method,
                path: reqUrl,
                headers: outHeaders,
              },
              (upRes) => {
                onResponse(upRes);
                resolve();
              },
            );
            upReq.on("error", reject);
            if (!buffered) {
              const abort = () => {
                if (!clientRes.writableEnded && !upReq.destroyed) upReq.destroy();
              };
              const detach = () => clientRes.off("close", abort);
              clientRes.on("close", abort);
              upReq.on("error", detach);
              upReq.on("response", (upRes) => {
                upRes.on("end", detach);
                upRes.on("error", detach);
              });
            }
            upReq.end(body);
          }),
      );
    let forwarded: Promise<UpstreamResponse> | undefined;
    const forward = () => {
      forwarded ??= new Promise<UpstreamResponse>((resolve, reject) => {
        send(true, (upRes) => {
          const chunks: Buffer[] = [];
          upRes.on("data", (chunk: Buffer) => chunks.push(chunk));
          upRes.on("error", reject);
          upRes.on("end", () => {
            const body = Buffer.concat(chunks);
            resolve({
              status: upRes.statusCode ?? 502,
              headers: upRes.headers,
              body,
              text: () => body.toString("utf8"),
              json: <T>() => JSON.parse(body.toString("utf8")) as T,
            });
          });
        }).catch(reject);
      });
      return forwarded;
    };
    const ctx: ProxyHttpContext = {
      method: clientReq.method ?? "GET",
      url: reqUrl,
      pathname: parsed.pathname,
      searchParams: parsed.searchParams,
      headers,
      readBody,
      readJson: async <T>() => JSON.parse((await readBody()).toString("utf8")) as T,
      forward,
    };
    const result = options.onRequest ? await options.onRequest(ctx) : undefined;
    if (isDestroy(result)) {
      clientReq.socket.destroy();
      return;
    }
    if (result) {
      if (!bodyPromise) clientReq.resume();
      writeReply(clientRes, result, upstream);
      return;
    }
    if (forwarded) {
      const up = await forwarded;
      writeReply(clientRes, { status: up.status, headers: up.headers, body: up.body }, upstream);
      return;
    }
    await send(false, (upRes) => {
      clientRes.writeHead(upRes.statusCode ?? 502, backHeaders(upRes.headers, upstream));
      upRes.pipe(clientRes);
    });
  };

  const server = createHttpServer((clientReq, clientRes) => {
    if (options.keepAlive === false) clientRes.shouldKeepAlive = false;
    handle(clientReq, clientRes).catch(() => {
      if (clientRes.headersSent) {
        clientRes.destroy();
        return;
      }
      clientRes.writeHead(502, { "content-type": "application/json" });
      clientRes.end(JSON.stringify({ error: { code: "bad_gateway", message: "proxy error" } }));
    });
  });

  server.on("connection", (socket) => {
    sockets.add(socket);
    socket.on("close", () => sockets.delete(socket));
  });

  server.on("upgrade", (req: IncomingMessage, clientSocket: Socket, head: Buffer) => {
    let upSocket: Socket | null = null;
    const teardown = () => {
      if (upSocket && !upSocket.destroyed) upSocket.destroy();
      if (!clientSocket.destroyed) clientSocket.destroy();
    };
    clientSocket.on("error", teardown);
    const upstream = targetUrl();
    const reqUrl = req.url ?? "/";
    const pathname = new URL(reqUrl, upstream.origin).pathname;
    const hook = options.onUpgrade
      ? Promise.resolve(options.onUpgrade({ url: reqUrl, pathname, headers: req.headers }))
      : Promise.resolve(undefined);
    hook.then((refusal) => {
      if (clientSocket.destroyed) return;
      if (refusal) {
        const reason = refusal.reason ?? statusText(refusal.status);
        clientSocket.end(
          `HTTP/1.1 ${refusal.status} ${statusText(refusal.status)}\r\nConnection: close\r\nContent-Type: text/plain\r\nContent-Length: ${Buffer.byteLength(reason)}\r\n\r\n${reason}`,
        );
        return;
      }
      const socket = netConnect(Number(upstream.port), upstream.hostname, () => {
        let raw = `${req.method} ${reqUrl} HTTP/${req.httpVersion}\r\n`;
        for (const [key, value] of Object.entries(forwardHeaders(req.headers, upstream.host))) {
          if (value === undefined) continue;
          if (options.onServerMessage && key === "sec-websocket-extensions") continue;
          for (const item of Array.isArray(value) ? value : [value]) raw += `${key}: ${item}\r\n`;
        }
        socket.write(`${raw}\r\n`);
        if (head.length > 0) socket.write(head);
        if (options.onServerMessage) {
          pipeServerMessages(socket, clientSocket, options.onServerMessage);
        } else socket.pipe(clientSocket);
        clientSocket.pipe(socket);
      });
      upSocket = socket;
      serial += 1;
      const pair = { serial, pathname, client: clientSocket, upstream: socket, closing: false };
      pairs.add(pair);
      sockets.add(socket);
      const drop = () => pairs.delete(pair);
      socket.on("close", () => {
        sockets.delete(socket);
        drop();
        if (!pair.closing && !clientSocket.destroyed) clientSocket.destroy();
      });
      clientSocket.on("close", () => {
        drop();
        teardown();
      });
      socket.on("error", () => {
        if (!pair.closing && !clientSocket.destroyed) clientSocket.destroy();
      });
    }, teardown);
  });

  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", () => resolve()));
  proxyHost = `127.0.0.1:${(server.address() as AddressInfo).port}`;
  const origin = `http://${proxyHost}`;

  const handles = (match?: (pathname: string) => boolean): ProxyWebSocket[] =>
    [...pairs]
      .filter((pair) => !match || match(pair.pathname))
      .map((pair) => ({
        serial: pair.serial,
        pathname: pair.pathname,
        close(code = 1000, reason = "") {
          pairs.delete(pair);
          pair.closing = true;
          pair.upstream.unpipe(pair.client);
          pair.client.unpipe(pair.upstream);
          pair.client.end(wsCloseFrame(code, reason), () => pair.upstream.destroy());
          pair.client.setTimeout(2_000, () => pair.client.destroy());
        },
        destroy() {
          pairs.delete(pair);
          pair.upstream.destroy();
          pair.client.destroy();
        },
      }));

  return {
    url: origin,
    origin,
    rewriteUrl(url: string) {
      const parsed = new URL(url);
      const upstream = targetUrl();
      if (parsed.host !== upstream.host) return url;
      return `${origin}${parsed.pathname}${parsed.search}${parsed.hash}`;
    },
    webSockets: handles,
    closeWebSockets(closeOptions: WebSocketCloseOptions = {}) {
      const open = handles(closeOptions.match);
      for (const socket of open) socket.close(closeOptions.code, closeOptions.reason);
      return open.length;
    },
    destroyWebSockets(match?: (pathname: string) => boolean) {
      const open = handles(match);
      for (const socket of open) socket.destroy();
      return open.length;
    },
    close: () =>
      new Promise<void>((resolve) => {
        for (const pair of pairs) {
          pair.upstream.destroy();
          pair.client.destroy();
        }
        pairs.clear();
        for (const socket of sockets) socket.destroy();
        sockets.clear();
        server.closeAllConnections();
        server.close(() => resolve());
      }),
  };
}
