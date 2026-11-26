#!/usr/bin/env python3
"""모델 13: 모바일 QA 작업 하나(요청·플랫폼·attempt)의 임대와 결과. 서버 S(Desk DB 의 qa_* 표) ↔ QA 노드 N(Mac).

af 의 상태가 아니다. 새 파일 design/model/qa_lease_model.py 로 두고 abort_model 의 탐색기를 빌려 쓴다.
  att  서버의 작업 상태: Q 대기, LS 임대(시작 전), RN 실행 중, UK 미확인, RP 결과 기록됨, CN 취소 완료
  h    노드가 쥔 것: 0 없음, 1 임대를 받음, 2 started 를 보냈고 ack 를 기다림(기기는 아직 안 건드림),
       3 기기에서 실행 중(저널에 시작 표지), 4 저널에 결과 있음, 5 시작 표지만 있고 프로세스가 죽음
  hs   노드가 쥔 임대가 낡았다(서버가 그 임대를 거둬 갔다)
  rw   가는 응답: 0 없음, 1 claim 의 임대, 2 started 의 ack, 3 report 의 ack
  jn   노드 저널의 이 작업 항목: 0 없음, 1 열림(시작 표지나 결과가 있다), 2 닫힘(ack 를 받았거나 최종 거절)
  dv   기기를 QA 프로세스가 점유 중     execs 기기에서 실행을 시작한 횟수
  res  서버에 기록된 결과(0 없음, 1 PASS, 2 FAIL, 3 BLOCKED)     jres 노드 저널의 결과
  res0 처음 기록된 결과(검사용 그림자 변수. 구현에는 없다)
  link, nd(노드 프로세스), cq(사용자가 취소를 요청)

안전  Q1 작업 하나는 기기에서 한 번만 실행을 시작한다.   Q2 기록된 결과는 바뀌지 않는다(res == res0).
      Q3 서버가 끝 상태(결과 기록됨, 취소 완료)로 보이면 기기는 점유돼 있지 않다.
수렴  Q4 노드와 연결이 살아 있는 끝 상태는 '결과 기록됨' 또는 '취소 완료'다.
      Q5 노드가 없는 끝 상태에 '임대'나 '실행 중'이 남지 않는다(대기 또는 미확인으로 내려간다).
"""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from abort_model import explore, found, report  # noqa: E402

Q, LS, RN, UK, RP, CN = range(6)
F13 = ["att", "h", "hs", "rw", "jn", "dv", "execs", "res", "jres", "link", "nd", "cq", "res0"]
IX13 = {n: i for i, n in enumerate(F13)}
INIT13 = (Q, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0)
BASE13 = dict(lease_expiry=True, requeue_running=False, journal_exclusive=True, start_ack_first=True, rerun_on_restart=False,
              reap_before_report=True, cancel_optimistic=False, first_wins=True, late_report=True,
              clock_jump=False)


def U13(s, **kw):
    t = list(s)
    for k, v in kw.items():
        t[IX13[k]] = v
    return tuple(t)


def trans13(s, c):
    att, h, hs, rw, jn, dv, execs, res, jres, link, nd, cq, res0 = s
    o = []
    E = lambda lab, **kw: o.append((lab, "env", U13(s, **kw)))
    P = lambda lab, **kw: o.append((lab, "prog", U13(s, **kw)))
    up = link == 1 and nd == 1

    def start(lab, force=False, **kw):
        if jn != 0 and c["journal_exclusive"] and not force:
            # 저널의 배타 예약(O_EXCL)이 실패한다: 기기를 건드리지 않고 저널에 있는 것으로 보고한다
            o.append((lab + " → 저널에 이미 있음: 실행하지 않고 저널의 것으로 보고", "prog",
                      U13(s, h=(4 if jres else 5), jn=1, **kw)))
        elif execs >= 1:
            o.append((lab, "prog", "Q1 같은 작업이 기기에서 두 번 실행을 시작했다"))
        else:
            o.append((lab, "prog", U13(s, h=3, jn=1, dv=1, execs=execs + 1, **kw)))

    # ---- 안전(상태 술어) --------------------------------------------------
    if att in (RP, CN) and dv == 1:
        o.append(("검사", "env", "Q3 끝 상태인데 기기가 점유돼 있다"))
    if res0 != 0 and res != res0:
        o.append(("검사", "env", "Q2 기록된 결과가 처음 기록과 다르다"))
    # ---- 환경 -------------------------------------------------------------
    if link == 1:
        E("net:연결 끊김(가던 응답은 유실)", link=0, rw=0)
    else:
        E("net:연결 복구", link=1)
    if nd == 1:
        E("fault:노드 프로세스가 죽음(자식은 기기에 남을 수 있다)", nd=0, rw=0, h={1: 0, 2: 0, 3: 5}.get(h, h))
    else:
        E("노드 재시작", nd=1)
    if rw:
        E("net:응답 유실", rw=0)
    if cq == 0 and att in (Q, LS, RN, UK):
        if att == Q:
            E("user:QA 취소(아무도 쥐지 않음) → 취소 완료", cq=1, att=CN)
        elif c["cancel_optimistic"]:
            E("user:QA 취소 → [변이] 바로 '취소 완료'", cq=1, att=CN)
        else:
            E("user:QA 취소 → '취소 요청됨'", cq=1)
    if up and res != 0 and h == 4:
        other = 1 if res != 1 else 2
        if c["first_wins"]:
            E("bug:노드가 다른 내용으로 다시 보고 → 409, 변화 없음", h=h)
        else:
            E("bug:노드가 다른 내용으로 다시 보고 → [변이] 덮어씀", res=other)
    if c["clock_jump"]:
        if att == LS:
            E("clock:시계가 뛰어 임대가 일찍 만료(시작 전) → 대기", att=Q, hs=(1 if (h in (1, 2) or rw == 1) else hs))
        elif att == RN:
            E("clock:시계가 뛰어 임대가 일찍 만료(실행 중) → 미확인", att=UK)
    # ---- 진행: 서버 --------------------------------------------------------
    silent = link == 0 or nd == 0 or (h == 0 and rw == 0)
    if c["lease_expiry"] and silent:
        if att == LS:
            P("S:heartbeat 없음, 임대 만료(시작 전) → 대기", att=Q, hs=(1 if (h in (1, 2) or rw == 1) else hs))
        elif att == RN:
            if c["requeue_running"]:
                P("S:[변이] 임대 만료(실행 중) → 대기", att=Q, hs=(1 if h else hs))
            else:
                P("S:heartbeat 없음, 임대 만료(실행 중) → 미확인", att=UK)
    if att == Q and cq == 1:
        P("S:취소 요청 + 아무도 쥐지 않음 → 취소 완료", att=CN)
    # ---- 진행: 노드 --------------------------------------------------------
    if up and h == 0 and rw == 0:
        if att == Q and cq == 0:
            P("N:claim → S 가 임대를 줌", att=LS, rw=1, hs=0)
        elif att == LS:
            P("N:claim → S 가 같은 임대를 다시 줌", rw=1, hs=0)
        elif att == RN and jn == 0:
            P("N:claim → S 가 '실행 중'인 임대를 알려 줌(ack 유실 뒤 재시작). 저널에 없음 → ack 로 취급", rw=2, hs=0)
        elif att == UK and jn == 0:
            P("N:claim → S 가 '미확인'인 임대를 알려 줌. 저널에 없음 → 반납, 대기로", att=Q)
        elif att in (RN, UK) and jn == 1:
            P("N:claim → S 가 쥐고 있던 임대를 알려 줌. 저널에 있음 → 저널의 것으로 보고 준비", h=(4 if jres else 5), hs=0)
    if up and rw == 1:
        P("N:임대 수신", h=1, rw=0)
    if nd == 1 and h == 1 and rw == 0:
        if not c["start_ack_first"]:
            start("N:[변이] started 의 ack 없이 기기 실행 시작")
        elif link == 1:
            if att == LS and hs == 0 and cq == 1:
                P("N:started → S 가 취소 요청을 보고 임대를 거둠 → 취소 완료", att=CN, h=0)
            elif att == LS and hs == 0:
                P("N:started → S 가 '실행 중'으로 기록, ack 를 보냄", att=RN, h=2, rw=2)
            else:
                P("N:started → S 가 거절(낡은 임대) → 실행하지 않고 버림", h=0, hs=0)
    if up and h == 2 and rw == 2:
        start("N:started 의 ack 수신 → 저널에 시작 표지, 기기 실행 시작", rw=0)
    if up and h == 0 and rw == 2:
        start("N:재시작 뒤 ack 수신 → 저널에 시작 표지, 기기 실행 시작", rw=0)
    if up and h == 2 and rw == 0:
        if att == RN and hs == 0:
            P("N:ack 유실 → started 를 다시 보냄(같은 임대) → S 가 ack 를 다시 보냄", rw=2)
        elif att == UK and hs == 0 and jn == 0:
            P("N:ack 유실 뒤 임대 만료 → 저널에 없음 → 반납, 대기로", att=Q, h=0)
        else:
            P("N:started 재시도 → S 가 거절 → 버림", h=0, hs=0)
    if nd == 1 and h == 3:
        if cq == 1 and link == 1:
            P("N:실행 중 취소 확인 → 프로세스 종료·기기 반납 뒤 ack", h=0, dv=0, att=(CN if att in (RN, UK) else att))
        for r, name in ((1, "PASS"), (2, "FAIL"), (3, "BLOCKED")):
            P("N:실행 끝(%s), 저널에 결과, 기기 반납" % name, h=4, jres=r, dv=0)
    if nd == 1 and h == 5:
        if c["rerun_on_restart"]:
            start("N:[변이] 재시작 뒤 저널을 무시하고 자동 재실행", force=True)
        elif c["reap_before_report"]:
            P("N:재시작, 시작 표지만 있음 → 남은 자식 종료·기기 반납 → BLOCKED(interrupted) 를 저널에", h=4, jres=3, dv=0)
        else:
            P("N:[변이] 재시작, 남은 자식을 확인하지 않고 BLOCKED(interrupted) 를 저널에", h=4, jres=3)
    if up and h == 4 and rw == 0:
        ok_state = att in ((RN, UK) if c["late_report"] else (RN,))
        if ok_state and hs == 0 and res == 0:
            P("N:증거를 올린 뒤 결과 보고 → S 가 기록, ack 를 보냄", res=jres, res0=jres, att=RP, rw=3)
        elif att == RP and res == jres:
            P("N:같은 결과를 다시 보고 → 200(변화 없음), ack 를 다시 보냄", rw=3)
        else:
            P("N:결과 보고 → S 가 거절(취소됨, 낡은 임대) → 저널을 닫음", h=0, hs=0, jn=(1 if hs else 2))
    if up and h == 4 and rw == 3:
        P("N:report 의 ack 수신 → 저널을 닫음", h=0, rw=0, jn=2)
    return o


def sinks13(s):
    att, h, hs, rw, jn, dv, execs, res, jres, link, nd, cq, res0 = s
    bad = []
    if link == 1 and nd == 1:
        if att not in (RP, CN):
            bad.append("Q4")
    elif att in (LS, RN):
        bad.append("Q5")
    return bad


def check13(name, kw, must=(), never=(), show=False):
    cfg = dict(BASE13, **kw)
    res = explore(trans13, INIT13, cfg, sinks13)
    ok = report(name, res, F13, not must, detail=show)
    got = set(n.split("(")[0] for n in found(res))
    missing = [m for m in must if m not in got]
    extra = [m for m in never if m in got]
    if must:
        print("    기대 성질 %s: %s" % (",".join(must), "나옴" if not missing else "!! 안 나옴"))
    if never:
        print("    나오면 안 되는 성질 %s: %s" % (",".join(never), "안 나옴" if not extra else "!! 나옴"))
    return ok and not missing and not extra


def main13(show=False):
    ok = True
    print("== 모델 13: QA 임대와 결과(응답 유실, 노드 재시작, 취소, 재제출) ==")
    ok &= check13("설계(모든 장치 켬)", {})
    print("-- 겹침 확인: 꺼도 반례가 없어야 한다")
    ok &= check13("시계가 뛰어 임대가 일찍 만료돼도", dict(clock_jump=True))
    ok &= check13("노드 저널의 배타 예약 끔(서버가 실행 중 만료를 되돌리지 않으므로)", dict(journal_exclusive=False))
    print("-- 변이: 지정한 성질의 반례가 나와야 한다")
    muts = [
        (dict(requeue_running=True), "qa_requeue_running 실행 중 만료를 대기로 되돌림", ("Q3",), ("Q1",)),
        (dict(requeue_running=True, journal_exclusive=False), "qa_requeue_no_journal 되돌림 + 저널 예약 없음", ("Q1",), ()),
        (dict(rerun_on_restart=True), "qa_rerun_on_restart 재시작 뒤 저널을 무시하고 재실행", ("Q1",), ()),
        (dict(start_ack_first=False), "qa_no_start_ack ack 없이 기기 실행 시작", ("Q3",), ()),
        (dict(first_wins=False), "qa_overwrite 다른 내용의 재보고가 덮어씀", ("Q2",), ()),
        (dict(cancel_optimistic=True), "qa_cancel_optimistic 누르자마자 '취소 완료'", ("Q3",), ()),
        (dict(reap_before_report=False), "qa_no_reap 남은 자식을 확인하지 않고 보고", ("Q3",), ()),
        (dict(late_report=False), "qa_no_late_report 미확인 뒤의 늦은 보고를 받지 않음", ("Q4",), ()),
        (dict(lease_expiry=False), "qa_no_lease_expiry 임대에 기한 없음", ("Q5",), ()),
    ]
    n = 0
    for kw, name, must, never in muts:
        good = check13(name, kw, must, never, show)
        n += 1 if good else 0
        ok &= good
    print("변이 검출: %d / %d" % (n, len(muts)))
    return ok


if __name__ == "__main__":
    good = main13("--trace" in sys.argv)
    print("결과: %s" % ("기대대로" if good else "기대와 다른 항목 있음"))
    sys.exit(0 if good else 1)
