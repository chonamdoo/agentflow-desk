import type {
  PersonalAnswer,
  PersonalConnection,
  PersonalManagement,
  PersonalTarget,
  Snapshot,
} from "@codeden/contracts";
import {
  hashKey,
  type QueryClient,
  QueryClientContext,
  replaceEqualDeep,
} from "@tanstack/react-query";
import { useCallback, useContext, useReducer, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useOptionalClient } from "@/lib/api";
import { useOptionalSnapshotData } from "@/lib/queries";
import { snapshotKey, snapshotQueryOptions } from "@/lib/snapshot-inbox";
import { PersonalActionsPanel } from "./personal-actions-panel";
import * as api from "./personal-api";

const names = { gmail: "Gmail", google_calendar: "Google 캘린더" };
const states = {
  readable: "조회 허용됨",
  connected: "연결됨",
  reauth_required: "재인증 필요",
  insufficient_scope: "권한 부족",
  source_unavailable: "일시 장애",
  refresh_required: "인증 갱신 필요",
  cleanup_pending: "해제 중",
};
const operations = {
  "mail.list": "메일 목록",
  "mail.read": "선택한 메일 본문",
  "calendar.availability": "빈 시간",
};
const reasons: Record<string, string> = {
  owner_required: "이 기기의 설치 소유자만 관리할 수 있습니다.",
  permission_changed: "연결 또는 허용이 바뀌었습니다. 계정을 다시 선택하세요.",
  reauth_required: "인증이 만료됐거나 거절됐습니다. 계정을 다시 연결하세요.",
  insufficient_scope: "요청한 권한을 확인한 뒤 다시 연결하세요.",
  missing_items: "일부 메일을 읽지 못했습니다. 조건을 좁혀 다시 조회하세요.",
  more_pages: "다음 페이지가 남았습니다. 조건을 좁혀 다시 조회하세요.",
  disabled: "조회가 꺼져 있습니다. 허용할 봇과 작업을 선택하세요.",
  invalid_input: "별칭은 제어 문자를 제외하고 40자까지 쓸 수 있습니다.",
  invalid_oauth_input: "로그인 설정을 확인하세요.",
  personal_read_denied: "이 대화의 작업 허용을 확인하세요.",
  revocation_unconfirmed: "해제 결과를 확인할 수 없습니다. 목록을 다시 확인하세요.",
  source_unavailable: "서비스에 연결하지 못했습니다. 잠시 뒤 다시 시도하세요.",
  connector_read_unavailable:
    "지금은 개인 데이터를 조회할 수 없습니다. 허용 설정은 그대로 관리할 수 있습니다.",
};
const control = "min-w-0 w-full rounded-md border border-line bg-sunk p-2 text-sm";
const card = "flex min-w-0 flex-col gap-3 rounded-lg border border-line bg-s1 p-4";
type Action = (signal: AbortSignal, reqSeq: number) => Promise<string | undefined>;
type Preview = Awaited<ReturnType<typeof api.preview>>;
type Grant = PersonalConnection["grants"][number];
type Expected = Pick<Grant, "botId" | "contextKind" | "contextId" | "operation">;

const SNAPSHOT_VERIFY_TIMEOUT_MS = 5000;
const lockedClients = new WeakSet<QueryClient>();

function settleWithSignal<T>(
  promise: Promise<T>,
  signal: AbortSignal | undefined,
  deadline: number,
): Promise<T> {
  signal?.throwIfAborted();
  const remaining = Math.max(0, deadline - Date.now());
  return new Promise<T>((resolve, reject) => {
    const onAbort = () => {
      clearTimeout(timer);
      reject(signal?.reason ?? new DOMException("Aborted", "AbortError"));
    };
    const timer = setTimeout(() => {
      signal?.removeEventListener("abort", onAbort);
      reject(new Error("snapshot_timeout"));
    }, remaining);
    signal?.addEventListener("abort", onAbort, { once: true });
    promise.then(
      (value) => {
        clearTimeout(timer);
        signal?.removeEventListener("abort", onAbort);
        resolve(value);
      },
      (error) => {
        clearTimeout(timer);
        signal?.removeEventListener("abort", onAbort);
        reject(error);
      },
    );
  });
}

export function PersonalManager({ blocked }: { blocked: boolean }) {
  if (blocked)
    return (
      <p className="text-sm text-muted-foreground">
        서버가 연결 관리를 허용할 때 개인 계정을 설정할 수 있습니다.
      </p>
    );
  return <AccountPanel />;
}

function AccountPanel() {
  const [page, storePage] = useState<PersonalManagement>();
  const pageRef = useRef<PersonalManagement>(undefined);
  const setPage = useCallback((next: PersonalManagement | undefined) => {
    pageRef.current = next;
    storePage(next);
  }, []);
  const [notice, setNotice] = useState("");
  const [busy, setBusy] = useState(false);
  const [id, setId] = useState("");
  const [service, setService] = useState<api.Service>();
  const [url, setUrl] = useState("");
  const ticket = useRef<AbortController | null>(null);
  const seq = useRef(0);
  const [epoch, advance] = useState(0);
  const isCurrentSeq = useCallback((reqSeq: number) => seq.current === reqSeq, []);
  const queryClient = useContext(QueryClientContext);
  const client = useOptionalClient();
  useOptionalSnapshotData((s) => s.capabilities, undefined);
  const [, rerender] = useReducer((n: number) => n + 1, 0);
  const gate = useRef({ reads: false, round: 0, eligible: false });
  const verifySeq = useRef(0);
  const shift = useCallback(
    (reads: boolean) => {
      const next = !queryClient || lockedClients.has(queryClient) ? false : reads;
      if (gate.current.reads !== next) {
        gate.current = { ...gate.current, reads: next, round: gate.current.round + 1 };
      }
    },
    [queryClient],
  );
  const closeReads = useCallback(() => {
    verifySeq.current += 1;
    const wasLocked = !queryClient || lockedClients.has(queryClient);
    if (queryClient) lockedClients.add(queryClient);
    const shouldBump = gate.current.reads || !wasLocked;
    gate.current = {
      reads: false,
      round: shouldBump ? gate.current.round + 1 : gate.current.round,
      eligible: false,
    };
    if (shouldBump) rerender();
  }, [queryClient]);
  const readRound = useCallback(() => {
    if (!queryClient || lockedClients.has(queryClient)) {
      shift(false);
      return -1;
    }
    const state = queryClient.getQueryState<Snapshot>(snapshotKey);
    const reads = state?.status === "success" && api.canRead(state.data?.capabilities);
    shift(reads);
    return reads ? gate.current.round : -1;
  }, [queryClient, shift]);
  const verifyReads = useCallback(
    async (signal?: AbortSignal) => {
      if (!queryClient || !client) return false;
      signal?.throwIfAborted();
      const myVerify = ++verifySeq.current;
      const deadline = Date.now() + SNAPSHOT_VERIFY_TIMEOUT_MS;
      const opts = {
        ...snapshotQueryOptions(client, queryClient),
        staleTime: 0,
        retry: false,
      };
      try {
        if (queryClient.getQueryState<Snapshot>(snapshotKey)?.fetchStatus === "fetching") {
          await settleWithSignal(
            queryClient.fetchQuery(opts).catch(() => undefined),
            signal,
            deadline,
          );
          signal?.throwIfAborted();
          if (verifySeq.current !== myVerify) return false;
        }
        const snap = await settleWithSignal(queryClient.fetchQuery(opts), signal, deadline);
        signal?.throwIfAborted();
        if (verifySeq.current !== myVerify) return false;
        const before = gate.current.round;
        lockedClients.delete(queryClient);
        gate.current = { ...gate.current, eligible: false };
        const usable = readRound() >= 0 && api.canRead(snap.capabilities);
        if (gate.current.round !== before) rerender();
        return usable;
      } catch (error) {
        if (!signal?.aborted && verifySeq.current === myVerify) {
          closeReads();
        }
        throw error;
      }
    },
    [queryClient, client, closeReads, readRound],
  );
  const cancel = useCallback(() => {
    seq.current += 1;
    ticket.current?.abort();
    ticket.current = null;
    setBusy(false);
    setUrl("");
    setNotice("");
    advance((v) => v + 1);
  }, []);
  const sync = useCallback(
    async (action?: Action) => {
      const mySeq = ++seq.current;
      ticket.current?.abort();
      const next = new AbortController();
      ticket.current = next;
      const { signal } = next;
      setBusy(true);
      setNotice("");
      try {
        const message = await action?.(signal, mySeq);
        if (signal.aborted || seq.current !== mySeq) return;
        const view = await api.loadAccounts(signal);
        if (signal.aborted || seq.current !== mySeq) return;
        setPage(view);
        if (message) setNotice(message);
      } catch (error) {
        if (signal.aborted || seq.current !== mySeq) return;
        const code = error instanceof api.PersonalFailure ? error.message : "";
        setNotice(reasons[code] ?? "상태를 확인하지 못했습니다. 새로고침 후 다시 시도하세요.");
        setPage(undefined);
        if (action) {
          const current = await api.loadAccounts(signal).catch(() => undefined);
          if (!signal.aborted && seq.current === mySeq) setPage(current);
        }
      } finally {
        if (!signal.aborted && seq.current === mySeq) {
          setBusy(false);
          setUrl("");
          ticket.current = null;
        }
      }
    },
    [setPage],
  );
  const mount = useCallback(
    (node: HTMLElement | null) => {
      if (!node) return;
      void sync();
      const hash = hashKey(snapshotKey);
      let off: (() => void) | undefined;
      if (queryClient) {
        off = queryClient.getQueryCache().subscribe((event) => {
          if (event.query.queryHash !== hash) return;
          const before = gate.current.round;
          if (event.type === "updated") {
            const { action } = event;
            if (action.type === "fetch") {
              if (lockedClients.has(queryClient) && event.query.state.fetchStatus === "fetching") {
                gate.current = { ...gate.current, eligible: true };
              }
              return;
            }
            if (action.type === "error") {
              if (gate.current.eligible) {
                gate.current = { ...gate.current, eligible: false };
              }
              shift(false);
            } else if (action.type === "success") {
              if (!action.manual && gate.current.eligible) {
                lockedClients.delete(queryClient);
                gate.current = { ...gate.current, eligible: false };
              }
              shift(api.canRead(action.data?.capabilities));
            } else if (action.type === "setState") {
              if (event.query.state.fetchStatus !== "fetching" && gate.current.eligible) {
                gate.current = { ...gate.current, eligible: false };
              }
            } else return;
          } else if (event.type === "added" || event.type === "removed") {
            if (gate.current.eligible) {
              gate.current = { ...gate.current, eligible: false };
            }
          } else return;
          readRound();
          if (gate.current.round === before) return;
          if (event.type === "added") queueMicrotask(rerender);
          else rerender();
        });
      }
      return () => {
        off?.();
        verifySeq.current += 1;
        seq.current += 1;
        ticket.current?.abort();
      };
    },
    [sync, queryClient, readRound, shift],
  );
  const selected = page?.connections.find((a) => a.connectionId === id);
  const observe = useCallback(
    (node: HTMLDivElement | null) => {
      if (!node) return;
      let active = true;
      let timer: ReturnType<typeof setInterval> | undefined;
      const refresh = async () => {
        const current = pageRef.current;
        if (!current || ticket.current || document.hidden) return;
        const mySeq = seq.current;
        const next = new AbortController();
        ticket.current = next;
        try {
          const fresh = await api.loadAccounts(next.signal);
          if (
            active &&
            !next.signal.aborted &&
            seq.current === mySeq &&
            replaceEqualDeep(current, fresh) !== current
          ) {
            seq.current += 1;
            advance((v) => v + 1);
            setPage(fresh);
            setNotice("연결 상태가 바뀌었습니다. 다시 확인하세요.");
            void verifyReads(next.signal).catch(() => undefined);
          }
        } catch {
          if (active && !next.signal.aborted && seq.current === mySeq) {
            seq.current += 1;
            setPage(undefined);
            setNotice("접근 상태를 확인할 수 없습니다. 새로고침하세요.");
          }
        } finally {
          if (ticket.current === next) ticket.current = null;
        }
      };
      const start = () => {
        if (timer === undefined && !document.hidden) timer = setInterval(refresh, 5000);
      };
      const stop = () => {
        clearInterval(timer);
        timer = undefined;
      };
      const onVisibility = () => {
        if (document.hidden) {
          stop();
          return;
        }
        start();
        void refresh();
      };
      start();
      window.addEventListener("focus", refresh);
      document.addEventListener("visibilitychange", onVisibility);
      return () => {
        active = false;
        stop();
        window.removeEventListener("focus", refresh);
        document.removeEventListener("visibilitychange", onVisibility);
      };
    },
    [setPage, verifyReads],
  );
  return (
    <section ref={mount} className={card} data-testid="personal-manager" aria-label="개인 계정">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 className="font-semibold">개인 계정</h2>
        <Button
          variant="outline"
          size="sm"
          type="button"
          onClick={() => {
            cancel();
            void sync();
            void verifyReads().catch(() => undefined);
          }}
        >
          새로고침
        </Button>
      </div>
      <p className="text-sm text-muted-foreground">
        계정을 연결한 뒤 봇과 작업을 따로 허용하세요. 읽기만 가능합니다.
      </p>
      {notice && (
        <p role="status" className="text-sm">
          {notice}
        </p>
      )}
      <div ref={observe} className="flex flex-wrap gap-2">
        {page?.services.map((item) => (
          <Button
            key={item.kind}
            type="button"
            size="sm"
            variant="outline"
            disabled={busy}
            onClick={() => {
              cancel();
              setId("");
              setService(item);
            }}
          >
            {names[item.kind]} 연결
          </Button>
        ))}
      </div>
      {page && service && (
        <form
          key={service.kind}
          className={card}
          onSubmit={(event) => {
            event.preventDefault();
            const data = new FormData(event.currentTarget);
            void sync(async (signal) => {
              const linked = await api.login(
                signal,
                service,
                String(data.get("client") ?? ""),
                data.has("remember"),
                setUrl,
              );
              signal.throwIfAborted();
              setService(undefined);
              setId(linked);
              return "인증이 끝났습니다. 허용할 작업을 선택하세요.";
            });
          }}
        >
          <strong>{names[service.kind]} 계정 선택</strong>
          <p>
            계정 확인과 {service.kind === "gmail" ? "메일 읽기" : "기본 달력의 바쁜 시간 확인"}{" "}
            권한을 요청합니다.
          </p>
          {!service.configured && (
            <label htmlFor="personal-client">
              OAuth 클라이언트 ID
              <Input
                id="personal-client"
                required
                name="client"
                autoComplete="off"
                disabled={busy}
              />
            </label>
          )}
          <label>
            <input type="checkbox" name="remember" disabled={busy} /> 이 기기에 인증 정보 저장
          </label>
          <div className="flex flex-wrap gap-2">
            {url ? (
              <a className="underline" href={url} target="_blank" rel="noopener noreferrer">
                Google에서 계정 선택 및 인증
              </a>
            ) : (
              <Button disabled={busy} type="submit">
                로그인 준비
              </Button>
            )}
            <Button
              type="button"
              variant="outline"
              onClick={() => {
                cancel();
                setService(undefined);
              }}
            >
              취소
            </Button>
          </div>
        </form>
      )}
      {page?.connections.map((row) =>
        row.status === "cleanup_pending" ? (
          <div key={row.connectionId} className="flex flex-wrap items-center gap-2">
            해제 중
            <Button
              disabled={busy}
              variant="outline"
              size="sm"
              onClick={() =>
                void sync(async (signal) => {
                  await api.unlink(signal, row.connectionId);
                  return "정리가 끝났습니다.";
                })
              }
            >
              정리 재시도
            </Button>
          </div>
        ) : (
          <button
            key={row.connectionId}
            type="button"
            className="flex min-w-0 flex-wrap items-center gap-2 rounded-md border border-line p-3 text-left aria-pressed:border-action"
            aria-pressed={row.connectionId === id}
            onClick={() => {
              cancel();
              setService(undefined);
              setId(row.connectionId);
              void sync();
            }}
          >
            <strong>
              {names[row.kind]} #{row.number}
            </strong>
            <bdi className="min-w-0 break-all">{row.alias}</bdi>
            <span className="text-sm text-muted-foreground">{states[row.status]}</span>
          </button>
        ),
      )}
      {page && selected && selected.status !== "cleanup_pending" && (
        <Account
          key={[selected.connectionId, epoch].join("-")}
          account={selected}
          page={page}
          busy={busy}
          isCurrentSeq={isCurrentSeq}
          round={readRound()}
          readRound={readRound}
          closeReads={closeReads}
          verifyReads={verifyReads}
          sync={sync}
          replace={() => {
            setId("");
            setService(page.services.find((x) => x.kind === selected.kind));
          }}
        />
      )}
      <PersonalActionsPanel />
    </section>
  );
}

type Props = {
  account: PersonalConnection;
  page: PersonalManagement;
  busy: boolean;
  isCurrentSeq: (reqSeq: number) => boolean;
  round: number;
  readRound: () => number;
  closeReads: () => void;
  verifyReads: (signal: AbortSignal) => Promise<boolean>;
  sync: (action: Action) => Promise<void>;
  replace: () => void;
};

function Account({
  account: a,
  page,
  busy,
  isCurrentSeq,
  round,
  readRound,
  closeReads,
  verifyReads,
  sync,
  replace,
}: Props) {
  const [bots, setBots] = useState<Awaited<ReturnType<typeof api.loadBots>>>([]);
  const [scope, setScope] = useState<api.Scope>();
  const [answer, setAnswer] = useState<{
    data: PersonalAnswer;
    operation: Grant["operation"];
    version: number;
    round: number;
  }>();
  const [workflowSummary, setWorkflowSummary] = useState<{
    text: string;
    grant: Grant;
    version: number;
    round: number;
  }>();
  const [preview, setPreview] = useState<Preview>();
  const [confirm, setConfirm] = useState(false);
  const [query, setQuery] = useState<Record<string, unknown>>();
  const [target, setTarget] = useState<PersonalTarget>();
  const service = page.services.find((s) => s.kind === a.kind);
  const clear = () => {
    setAnswer(undefined);
    setWorkflowSummary(undefined);
    setTarget(undefined);
    setQuery(undefined);
  };
  const change = (action: Action) => {
    clear();
    setPreview(undefined);
    setConfirm(false);
    void sync(action);
  };
  const toggle = (g: Grant, allow: boolean) =>
    change(async (signal) => {
      await api.setGrant(signal, a, g, allow);
      signal.throwIfAborted();
      if (!allow) return "조회 허용을 해제했습니다.";
      const usable = await verifyReads(signal).catch(() => false);
      signal.throwIfAborted();
      return usable && readRound() >= 0
        ? "조회 허용을 저장했습니다."
        : "조회 허용을 저장했습니다. 개인 데이터 조회는 서버가 허용할 때 사용할 수 있습니다.";
    });
  const botName = (id: string) => bots.find((b) => b.botId === id)?.displayName ?? id;
  const allowed = (g: Grant) =>
    a.grants.some(
      (row) =>
        row.valid &&
        row.botId === g.botId &&
        row.contextKind === g.contextKind &&
        row.contextId === g.contextId &&
        row.operation === g.operation,
    );
  const chat = (operation: Grant["operation"]): Grant => ({
    botId: scope?.botId ?? "",
    contextKind: "direct",
    contextId: scope?.conversationId ?? "",
    operation,
    valid: false,
  });
  const ready =
    (a.status === "readable" || a.status === "connected") && a.providerStatus !== "reauth_required";
  const check = async (signal: AbortSignal, reqSeq: number, expected?: Expected) => {
    if (signal.aborted || !isCurrentSeq(reqSeq)) return false;
    const fresh = await api.loadAccounts(signal);
    if (signal.aborted || !isCurrentSeq(reqSeq)) return false;
    if (!api.current(fresh, a, expected)) throw new api.PersonalFailure("permission_changed");
    return true;
  };
  const guard = (
    expected: Expected,
    send: (signal: AbortSignal) => Promise<(round: number) => void>,
  ) =>
    change(async (signal, reqSeq) => {
      const start = readRound();
      if (start < 0) return reasons.connector_read_unavailable;
      const [usable, current] = await Promise.all([
        verifyReads(signal).catch(() => false),
        check(signal, reqSeq, expected),
      ]);
      if (!current) return undefined;
      if (!usable || readRound() !== start) return reasons.connector_read_unavailable;
      let show: (round: number) => void;
      try {
        show = await send(signal);
      } catch (error) {
        if (
          error instanceof api.PersonalFailure &&
          error.message === api.CONNECTOR_READ_UNAVAILABLE
        ) {
          closeReads();
          await verifyReads(signal).catch(() => false);
          signal.throwIfAborted();
          return reasons.connector_read_unavailable;
        }
        throw error;
      }
      const [still, latest] = await Promise.all([
        verifyReads(signal).catch(() => false),
        check(signal, reqSeq, expected),
      ]);
      if (!latest) return undefined;
      if (!still || readRound() !== start) return reasons.connector_read_unavailable;
      show(start);
      return undefined;
    });
  const read = (args: Record<string, unknown>, message?: PersonalTarget) => {
    if (!scope) return;
    const operation: Grant["operation"] =
      a.kind === "google_calendar" ? "calendar.availability" : message ? "mail.read" : "mail.list";
    guard(
      {
        botId: scope.botId,
        contextKind: "direct",
        contextId: scope.conversationId,
        operation,
      },
      async (signal) => {
        const result = await api.ask(signal, a, scope, args, message);
        return (start) => {
          setQuery(args);
          setAnswer({ data: result, operation, version: a.version, round: start });
        };
      },
    );
  };
  const affectedBots = new Set(a.grants.map((g) => g.botId)).size;
  const affectedWorkflows = new Set(
    a.grants.filter((g) => g.contextKind === "workflow").map((g) => g.contextId),
  ).size;
  return (
    <div className={card}>
      <p>
        {a.providerStatus === "unknown"
          ? "제공자 상태 미확인"
          : a.providerStatus === "verified"
            ? "최근 조회 성공"
            : "제공자 재인증 필요"}{" "}
        ·{" "}
        {a.remembered
          ? "기기에 저장됨"
          : a.remembered === false
            ? "현재 세션에서만 사용"
            : "저장 여부 미확인"}
      </p>
      {a.expiresAt && <p>인증 만료 {new Date(a.expiresAt).toLocaleString()}</p>}
      <form
        className="flex flex-wrap items-end gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          const alias = String(new FormData(e.currentTarget).get("alias") ?? "");
          change(async (signal) => {
            await api.rename(signal, a, alias);
            return "별칭을 저장했습니다.";
          });
        }}
      >
        <label htmlFor="personal-alias" className="min-w-0 grow">
          이 기기의 별칭
          <Input id="personal-alias" name="alias" defaultValue={a.alias ?? ""} autoComplete="off" />
        </label>
        <Button type="submit" variant="outline" size="sm" disabled={busy}>
          별칭 저장
        </Button>
      </form>
      {a.canRefresh && (a.status === "reauth_required" || a.status === "refresh_required") && (
        <Button
          disabled={busy}
          onClick={() =>
            change(async (s) => {
              await api.refresh(s, a);
              return "인증을 갱신했습니다.";
            })
          }
        >
          인증 갱신
        </Button>
      )}
      <strong>허용한 작업</strong>
      {a.grants.length === 0 && <p className="text-sm">이 계정에 허용한 작업이 없습니다.</p>}
      {a.grants.map((g) => (
        <div
          key={[g.botId, g.contextKind, g.contextId, g.operation].join("/")}
          className="flex flex-wrap items-center gap-2 break-all text-sm"
        >
          {botName(g.botId)} · {g.contextKind === "direct" ? "비공개 대화" : "워크플로"}{" "}
          {g.contextId} · {operations[g.operation]} {!g.valid && "사용 불가"}
          <Button size="sm" variant="outline" disabled={busy} onClick={() => toggle(g, false)}>
            허용 해제
          </Button>
        </div>
      ))}
      {ready && service && (
        <>
          <Button
            size="sm"
            variant="outline"
            disabled={busy}
            onClick={() =>
              change(async (signal) => {
                const next = await api.loadBots(signal);
                signal.throwIfAborted();
                setBots(next);
                setScope(undefined);
                return next.length ? "봇을 선택하세요." : "활성 봇이 없습니다.";
              })
            }
          >
            봇 목록 불러오기
          </Button>
          {bots.length > 0 && (
            <label>
              봇 선택
              <select
                className={control}
                disabled={busy}
                value={scope?.botId ?? ""}
                onChange={(e) => {
                  const bot = e.target.value;
                  setScope(undefined);
                  clear();
                  if (bot)
                    change(async (signal) => {
                      const next = await api.loadScope(signal, a, bot);
                      signal.throwIfAborted();
                      setScope(next);
                      return undefined;
                    });
                }}
              >
                <option value="">선택하세요</option>
                {bots.map((b) => (
                  <option value={b.botId} key={b.botId}>
                    {b.displayName} · {b.botId}
                  </option>
                ))}
              </select>
            </label>
          )}
          {scope && (
            <>
              <p className="break-all text-sm">
                {botName(scope.botId)} · 비공개 대화 {scope.conversationId}
              </p>
              <div className="flex flex-wrap gap-2">
                {service.operations.map((op) =>
                  allowed(chat(op)) ? null : (
                    <Button
                      key={op}
                      size="sm"
                      disabled={busy || (op === "mail.read" && !allowed(chat("mail.list")))}
                      onClick={() => toggle(chat(op), true)}
                    >
                      {operations[op]} 허용
                    </Button>
                  ),
                )}
              </div>
              {scope.workflows.map((w) => {
                const grant: Grant = {
                  contextKind: "workflow",
                  contextId: w.workflowId,
                  botId: scope.botId,
                  operation: "mail.list",
                  valid: false,
                };
                return (
                  <div key={w.workflowId} className="flex flex-wrap items-center gap-2 break-all">
                    워크플로 · {w.name}
                    {allowed(grant) ? (
                      round >= 0 && (
                        <Button
                          size="sm"
                          disabled={busy}
                          onClick={() =>
                            guard(grant, async (signal) => {
                              const { outcome } = await api.runWorkflow(
                                signal,
                                scope.botId,
                                w.workflowId,
                              );
                              return (start) =>
                                setWorkflowSummary({
                                  grant,
                                  version: a.version,
                                  round: start,
                                  text:
                                    names[a.kind] +
                                    " #" +
                                    a.number +
                                    " · " +
                                    w.definition.steps[0]?.args?.timeZone +
                                    " · 조회 " +
                                    outcome.readCount +
                                    "건 · 필터 통과 " +
                                    outcome.filteredCount +
                                    "건",
                                });
                            })
                          }
                        >
                          새로 조회
                        </Button>
                      )
                    ) : (
                      <Button size="sm" disabled={busy} onClick={() => toggle(grant, true)}>
                        워크플로 허용
                      </Button>
                    )}
                  </div>
                );
              })}
              {round < 0 && (
                <p className="text-sm text-muted-foreground">
                  서버가 개인 데이터 조회를 허용할 때 조회할 수 있습니다. 허용 설정은 계속 관리할 수
                  있습니다.
                </p>
              )}
              {round >= 0 &&
                allowed(chat(a.kind === "gmail" ? "mail.list" : "calendar.availability")) && (
                  <Question account={a} busy={busy} read={read} clear={clear} />
                )}
            </>
          )}
        </>
      )}
      {workflowSummary &&
        workflowSummary.version === a.version &&
        workflowSummary.round === round &&
        ready &&
        allowed(workflowSummary.grant) && (
          <section className={card} aria-label="워크플로 조회 결과">
            <p>{workflowSummary.text}</p>
            <Button variant="outline" disabled={busy} onClick={() => setWorkflowSummary(undefined)}>
              결과 닫기
            </Button>
          </section>
        )}
      {answer &&
        answer.version === a.version &&
        answer.round === round &&
        query &&
        ready &&
        scope &&
        allowed(chat(answer.operation)) && (
          <section className={card} aria-label="조회 결과">
            <p>{answer.data.summary}</p>
            <p className="text-xs text-muted-foreground">
              {names[a.kind]} #{a.number} · {answer.data.result.timeZone} ·{" "}
              {new Date(answer.data.result.observedAt).toLocaleString("ko-KR", {
                timeZone: answer.data.result.timeZone,
              })}
            </p>
            {answer.data.result.status === "partial" && (
              <p>일부 누락 · {answer.data.result.missing}건</p>
            )}
            {answer.data.result.nextCursor && <p>다음 페이지가 있습니다. 조건을 좁혀 주세요.</p>}
            {answer.data.result.items.map((row) =>
              "text" in row ? (
                <p key={answer.data.requestId} className="whitespace-pre-wrap break-all">
                  {row.text}
                </p>
              ) : "start" in row ? (
                <p key={row.start}>
                  {row.start} ~ {row.end}
                </p>
              ) : (
                <div key={row.receivedAt + row.sender + row.subject} className="break-all">
                  <bdi>{row.subject}</bdi> · <bdi>{row.sender}</bdi> · {row.receivedAt}
                  {allowed(chat("mail.read")) &&
                    answer.data.result.status === "ok" &&
                    !answer.data.result.nextCursor && (
                      <Button
                        disabled={busy}
                        size="sm"
                        variant="outline"
                        onClick={() => setTarget(row)}
                      >
                        상세 선택
                      </Button>
                    )}
                </div>
              ),
            )}
            {target && (
              <Button disabled={busy} onClick={() => read(query, target)}>
                선택한 메일 다시 확인 후 열기
              </Button>
            )}
            <Button variant="outline" disabled={busy} onClick={clear}>
              결과 닫기
            </Button>
          </section>
        )}
      <Button
        disabled={busy}
        variant="outline"
        size="sm"
        onClick={() => {
          clear();
          setConfirm(!confirm);
          setPreview(undefined);
        }}
      >
        연결 해제 및 재인증
      </Button>
      {confirm && (
        <div className={card}>
          <p>
            영향받는 봇 {affectedBots}개 · 자동화 {affectedWorkflows}개 · 작업 허용{" "}
            {a.grants.length}개가 사라집니다. 기존 대화는 남습니다. 삭제하려면 해당 대화의 삭제
            메뉴를 사용하세요.
          </p>
          <p>
            로컬 해제와 재인증은 제공자 권한을 취소하지 않습니다. 다시 연결하면 작업을 새로 허용해야
            합니다.
          </p>
          <div className="flex flex-wrap gap-2">
            {[false, true].map((again) => (
              <Button
                key={String(again)}
                disabled={busy}
                variant="danger"
                size="sm"
                onClick={() =>
                  change(async (signal) => {
                    await api.unlink(signal, a.connectionId);
                    signal.throwIfAborted();
                    if (again) replace();
                    return "로컬 연결을 해제했습니다. 제공자 취소는 요청하지 않았습니다.";
                  })
                }
              >
                {again ? "해제 후 재인증" : "로컬 연결 해제"}
              </Button>
            ))}
          </div>
          {preview ? (
            <>
              <p>
                같은 계정의 연결 {preview.affected.length}개에 재인증이 필요할 수 있습니다. 다른
                앱에도 영향을 줄 수 있습니다.
              </p>
              {preview.affected.map((item) => {
                const hit = page.connections.find((row) => row.connectionId === item.connectionId);
                return (
                  <p key={item.connectionId}>
                    {hit && hit.status !== "cleanup_pending"
                      ? `${names[hit.kind]} #${hit.number}`
                      : "상태 재확인 필요"}
                  </p>
                );
              })}
              <Button
                disabled={busy}
                variant="danger"
                onClick={() =>
                  change(async (signal) => {
                    const response = await api.revoke(signal, a, preview.previewId);
                    return (
                      (response.localDeleted ? "로컬 삭제 완료" : "로컬 정리 대기") +
                      " · 제공자 취소 " +
                      { accepted: "접수", unknown: "미확인", failed: "실패" }[response.remote]
                    );
                  })
                }
              >
                제공자 권한 취소 확인
              </Button>
            </>
          ) : (
            <Button
              variant="outline"
              disabled={busy}
              onClick={() =>
                void sync(async (signal) => {
                  const next = await api.preview(signal, a);
                  signal.throwIfAborted();
                  setPreview(next);
                  return undefined;
                })
              }
            >
              제공자 취소 영향 확인
            </Button>
          )}
        </div>
      )}
    </div>
  );
}

function Question({
  account: a,
  busy,
  read,
  clear,
}: {
  account: PersonalConnection;
  busy: boolean;
  read: (query: Record<string, unknown>) => void;
  clear: () => void;
}) {
  const calendar = a.kind === "google_calendar";
  const today = new Date(Date.now() + 9 * 3600000).toISOString().slice(0, 10);
  return (
    <form
      className={card}
      onChange={clear}
      onSubmit={(event) => {
        event.preventDefault();
        const data = new FormData(event.currentTarget);
        const date = String(data.get("date"));
        const start = `${date}T00:00:00+09:00`;
        const end = `${new Date(Date.parse(date) + 86400000).toISOString().slice(0, 10)}T00:00:00+09:00`;
        const window = { start, end, timeZone: "Asia/Seoul" };
        read(
          calendar
            ? { ...window, calendars: ["primary"], minMinutes: Number(data.get("minutes")) }
            : {
                ...window,
                mailbox: "INBOX",
                limit: 10,
                search: String(data.get("search") ?? "").trim(),
              },
        );
      }}
    >
      <label htmlFor="personal-date">
        조회 날짜 · 서울
        <Input
          id="personal-date"
          name="date"
          type="date"
          defaultValue={today}
          required
          disabled={busy}
        />
      </label>
      {calendar ? (
        <label htmlFor="personal-minutes">
          최소 빈 시간(분)
          <Input
            id="personal-minutes"
            type="number"
            name="minutes"
            required
            min={1}
            max={1440}
            defaultValue={60}
            disabled={busy}
          />
        </label>
      ) : (
        <label htmlFor="personal-search">
          받은편지함 검색어
          <Input
            id="personal-search"
            type="search"
            name="search"
            maxLength={200}
            disabled={busy}
            autoComplete="off"
          />
        </label>
      )}
      <Button type="submit" disabled={busy}>
        {calendar ? "기본 달력 빈 시간 조회" : "메일 목록 조회"}
      </Button>
    </form>
  );
}
