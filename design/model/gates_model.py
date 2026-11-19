#!/usr/bin/env python3
"""M1–M3의 착수 전 설계 게이트를 닫는 모델 (DESIGN.md §4.7, SPEC/M1.md–M3.md §0). 6판.

abort_model.py(M0의 기준)는 건드리지 않는다. 그 파일의 탐색기(explore, report)만 빌려 쓴다.
실행: python3 -I gates_model.py   (표준 라이브러리만. 몇 초)

모델 5  일시정지의 세대와 낡은 조정, 워커 잎 안에서 부른 일시정지 요청           (M1 G4, G7)
모델 6  보류: 취소 보류의 이행 의무, 전체 보류와 genesis 의 직렬화, 보류 중의 역할 세션 (M1 G3, M3 G1·G2)
모델 7  managed task 의 취소와 역할 세션의 수명                                  (M2 G1)
모델 8  범위 밖에서 run 을 위해 일하는 제어 프로세스                             (M2 G2)

전이의 두 종류(env, prog), 수렴과 활성의 판정 방식은 abort_model.py 와 같다.
"""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from abort_model import explore, report  # noqa: E402

L, P, A, N = 0, 1, 2, 3


def mk(names):
    ix = {n: i for i, n in enumerate(names)}

    def upd(s, **kw):
        t = list(s)
        for k, v in kw.items():
            t[ix[k]] = v
        return tuple(t)
    return upd


# ---------------------------------------------------------------------------
# 모델 5: 일시정지 → 재개 → 다시 일시정지 사이의 낡은 조정, 그리고 잎 안에서 부른 일시정지.
#   run L/P. w 워커, sup 감독자, fz 범위 동결, lock(0 없음, 1 일시정지 절차가 쥠).
#   ps 일시정지 절차의 단계(0 없음, 1 lock 쥠, 2 동결 확인됨). by(그 절차를 누가 하나: 0 사람, 1 감독자가 요청을 받아).
#   rk 낡은 조정 A(0 없음, 1 paused 를 읽고 범위 종료를 하려는 참, 2 종료 뒤 동결 해제를 하려는 참).
#   preq 일시정지 요청 파일(0 없음, 1 지금 감독자의 잎에서 나옴, 2 죽은 감독자의 잎에서 나온 낡은 것).
#   res 남은 재개 횟수.
#   안전 I7  낡은 조정은 살아 있는 run 의 워커를 끝내지 못한다.
#        I1b 일시정지된 run 에 구성원이 있으면 범위는 동결돼 있다(풀리면 fork 할 수 있다).
#        R1  낡은 일시정지 요청이 나중에 붙은 워커의 run 을 멈추지 않는다.
# ---------------------------------------------------------------------------
F5 = ["run", "w", "sup", "fz", "lock", "ps", "by", "rk", "preq", "res"]
U5 = mk(F5)
INIT5 = (L, 1, 1, 0, 0, 0, 0, 0, 0, 2)
BASE5 = dict(recheck_desired=True, recheck_empty=True, req_owner_check=True, req_gc=True, sup_handles_req=True)


def trans5(s, c):
    run, w, sup, fz, lock, ps, by, rk, preq, res = s
    o = []

    def E(lab, t):
        o.append((lab, "env", chk5(t)))

    def Pg(lab, t):
        o.append((lab, "prog", chk5(t)))
    U = lambda **kw: U5(s, **kw)
    # 사람의 일시정지와 재개
    if run == L and ps == 0 and lock == 0:
        E("user:af pause(범위 밖) — run lock 획득", U(ps=1, lock=1, by=0))
    if run == P and lock == 0 and w == 0 and fz == 0 and res > 0:
        E("user:af resume(범위가 비고 동결이 없음을 lock 아래에서 확인)", U(run=L, res=res - 1))
    # 일시정지 절차
    if ps == 1:
        Pg("pause:동결을 쓰고 frozen 1 을 확인", U(fz=1, ps=2))
    if ps == 2:
        Pg("pause:run.paused 기록, lock 해제" + (" (요청 파일을 지움)" if by == 1 else ""),
           U(run=P, lock=0, ps=0, preq=(0 if by == 1 else preq)))
    if ps != 0:
        E("crash:일시정지 절차", U(ps=0, lock=0))
    # 붙이기와 워커
    if run == L and w == 0 and lock == 0 and fz == 0:
        E("host:게이트를 지나 새 워커를 붙임", U(w=1, sup=1))
    if w:
        E("crash:worker", U(w=0))
    if sup:
        E("crash:감독자(PDEATHSIG 로 워커도 끝남)", U(sup=0, w=0, preq=(2 if preq == 1 else preq)))
    if sup and w == 0:
        Pg("감독자:자식이 끝남 → 끝남", U(sup=0, preq=(2 if preq == 1 else preq)))
    # 잎 안에서 부른 일시정지: 요청 파일만 공개한다(cgroup 파일에 쓰지 않는다)
    if run == L and w and fz == 0 and preq == 0:
        E("worker:잎 안에서 af pause → pause.request 공개, 종료 코드 4", U(preq=1))
    if preq == 1 and sup and c["sup_handles_req"]:
        if run == L and ps == 0 and lock == 0:
            Pg("감독자:요청을 봄 → 잎 밖에서 일시정지 절차를 시작", U(ps=1, lock=1, by=1))
        elif run != L:
            Pg("감독자:요청을 봤으나 살아 있는 run 이 아님 → 요청을 지움", U(preq=0))
    if preq == 2:
        if sup and run == L and ps == 0 and lock == 0 and not c["req_owner_check"]:
            E("감독자:요청의 주인을 확인하지 않고 처리", "R1 낡은 일시정지 요청이 새 워커의 run 을 멈춤")
        if c["req_gc"]:
            Pg("reconcile:주인(감독자)이 죽은 일시정지 요청을 지움", U(preq=0))
    # 새 조정(읽자마자 lock 아래에서 한다)
    if lock == 0:
        if run == P and w:
            Pg("reconcile:일시정지된 run 의 범위를 끝냄", U(w=0, sup=0, preq=(2 if preq == 1 else preq)))
        if run == P and w == 0 and fz:
            Pg("reconcile:빈 범위의 동결을 풂", U(fz=0))
        if run == L and fz and ps == 0:
            Pg("reconcile:기록 없는 동결을 풂", U(fz=0))
    # 낡은 조정 A
    if rk == 0 and run == P:
        if w:
            E("조정 A:paused 를 읽고 범위 종료를 하려다 멈춤", U(rk=1))
        elif fz:
            E("조정 A:paused 이고 비었음을 읽고 동결 해제를 하려다 멈춤", U(rk=2))
    if rk == 1:
        if c["recheck_desired"]:
            if lock == 0:
                if run == P:
                    E("조정 A:lock 아래에서 다시 읽음(여전히 paused) → 범위 종료, 다음은 동결 해제",
                      U(w=0, sup=0, rk=2, preq=(2 if preq == 1 else preq)))
                else:
                    E("조정 A:lock 아래에서 다시 읽으니 live → 그만둠", U(rk=0))
        elif run == L and w:
            E("조정 A:다시 읽지 않고 범위 종료", "I7 낡은 조정이 재개된 run 의 워커를 끝냄")
        else:
            E("조정 A:다시 읽지 않고 범위 종료", U(w=0, sup=0, rk=2, preq=(2 if preq == 1 else preq)))
    if rk == 2:
        if c["recheck_desired"] and c["recheck_empty"]:
            if lock == 0:
                if run == P and w == 0:
                    E("조정 A:lock 아래에서 paused 이고 비었음을 다시 확인 → 동결 해제", U(fz=0, rk=0))
                else:
                    E("조정 A:lock 아래에서 다시 읽으니 전제가 달라짐 → 그만둠", U(rk=0))
        elif c["recheck_desired"]:
            if lock == 0:
                if run == P:
                    E("조정 A:desired 만 다시 읽고 동결 해제", U(fz=0, rk=0))
                else:
                    E("조정 A:live → 그만둠", U(rk=0))
        else:
            E("조정 A:다시 읽지 않고 동결 해제", U(fz=0, rk=0))
    return o


def chk5(t):
    if isinstance(t, str):
        return t
    run, w, sup, fz, lock, ps, by, rk, preq, res = t
    if run == P and w and not fz:
        return "I1b 일시정지된 run 에 구성원이 있는데 동결이 풀림"
    if run == L and ps == 2 and not fz:
        return "I1b 일시정지 절차가 동결을 확인한 뒤 기록 전에 동결이 풀림"
    return t


def sinks5(s):
    run, w, sup, fz, lock, ps, by, rk, preq, res = s
    bad = []
    if ps != 0 or lock != 0 or fz != 0 or (run == P and w):
        bad.append("C")
    if preq != 0:
        bad.append("L1p")
    return bad


# ---------------------------------------------------------------------------
# 모델 6: 보류. 저장소 하나에 run 둘(r1 은 이미 있고 r2 는 starter 가 만든다), PM 역할 세션, 보류 하나(전체 보류로 본다).
#   gh 보류(0 없음, 1 일시정지, 2 취소). ghp 보류 명령의 단계(0 없음, 1 hold.set 을 적음, 2 저장소 lock 을 한 번 거침).
#   r 은 N 없음, L 진행, A 취소. i 는 취소 의사 표지. w 는 워커. st 는 starter(0 없음, 1 최종 확인을 지나 저장소 lock 을 쥠).
#   rl 저장소 제어 원장 lock(0 없음, 1 starter). pm 은 PM 역할 범위의 구성원. dr 은 보류 명령이 저장소 lock 을 한 번 거쳤다는 것.
#   안전 H1 보류 명령이 저장소 lock 을 거친 뒤에는 새 run 이 생기지 않는다.
#        H2 보류 중에 워커가 붙지 않는다.  H5 보류 중에 PM 이 뜨지 않는다.
#        H4 취소 보류는 살아 있는 run 을 남긴 채 풀리지 않는다.
#   수렴: 보류 중이면 워커·PM 이 0. 취소 보류면 모든 run 이 취소됨.
# ---------------------------------------------------------------------------
F6 = ["gh", "ghp", "r1", "i1", "w1", "r2", "i2", "w2", "st", "rl", "pm", "dr"]
U6 = mk(F6)
INIT6 = (0, 0, L, 0, 1, N, 0, 0, 0, 0, 1, 0)
BASE6 = dict(start_reads_hold=True, drain=True, spawn_gate=True, role_gate=True, clear_guard=True,
             cancel_obligation=True, reconcile_anyone=True)


def trans6(s, c):
    gh, ghp, r1, i1, w1, r2, i2, w2, st, rl, pm, dr = s
    o = []
    E = lambda lab, t: o.append((lab, "env", t))
    Pg = lambda lab, t: o.append((lab, "prog", t))
    U = lambda **kw: U6(s, **kw)
    live_unmarked = (r1 == L and not i1) or (r2 == L and not i2)
    # 보류 명령
    if gh == 0 and ghp == 0:
        E("user:af hold --pause(hold.set 기록)", U(gh=1, ghp=1))
        E("user:af hold --cancel(hold.set 기록)", U(gh=2, ghp=1))
    if ghp == 1:
        if not c["drain"]:
            Pg("hold:(저장소 lock 을 거치지 않고) 조정 시작", U(ghp=2, dr=1))
        elif rl == 0:
            Pg("hold:저장소 lock 을 한 번 잡았다 놓음(진행 중이던 최종 확인이 끝나기를 기다림)", U(ghp=2, dr=1))
    if ghp == 2:
        Pg("hold:명령 끝", U(ghp=0))
    if ghp != 0:
        E("crash:보류 명령", U(ghp=0))
    if gh != 0:
        if c["clear_guard"] and gh == 2 and live_unmarked:
            E("user:af hold --clear → 거절(표지 없는 살아 있는 run 이 남음)", s)
        elif gh == 2 and live_unmarked:
            E("user:af hold --clear", "H4 취소 보류가 살아 있는 run 을 남긴 채 풀림")
        elif ghp == 0:
            E("user:af hold --clear", U(gh=0, dr=0))
    # 시작
    if pm == 1 and st == 0 and r2 == N and rl == 0:
        if c["start_reads_hold"] and gh != 0:
            E("af start:최종 확인에서 보류를 봄 → 거부(on_hold)", s)
        else:
            E("af start:최종 확인 통과(저장소 lock 을 쥠)", U(st=1, rl=1))
    if st == 1:
        if gh != 0 and dr == 1:
            E("af start:genesis", "H1 보류 명령이 저장소 lock 을 거친 뒤에 새 run 이 생김")
        else:
            Pg("af start:genesis, 저장소 lock 해제", U(r2=L, st=0, rl=0))
        E("crash:starter", U(st=0, rl=0))
    # 워커와 PM
    for rn, wn, rv, wv, iv in (("r1", "w1", r1, w1, i1), ("r2", "w2", r2, w2, i2)):
        if rv == L and wv == 0 and not iv:
            if gh != 0 and not c["spawn_gate"]:
                E("워커 붙이기(%s)" % rn, "H2 보류 중에 워커가 붙음")
            elif gh == 0:
                E("워커 붙이기(%s, 게이트 통과)" % rn, U(**{wn: 1}))
        if wv:
            E("crash:worker(%s)" % rn, U(**{wn: 0}))
    if pm == 0:
        if gh != 0 and not c["role_gate"]:
            E("host:PM 을 다시 띄움", "H5 보류 중에 PM 이 뜸")
        elif gh == 0:
            E("host:PM 을 다시 띄움(역할 게이트 통과)", U(pm=1))
    else:
        E("crash:PM", U(pm=0))
    # 조정
    if c["reconcile_anyone"] or ghp != 0:
        if gh != 0 and pm:
            Pg("reconcile:PM 역할 범위를 끝냄", U(pm=0))
        for rn, wn, inn, rv, wv, iv in (("r1", "w1", "i1", r1, w1, i1), ("r2", "w2", "i2", r2, w2, i2)):
            if wv and (gh != 0 or rv == A or iv):
                Pg("reconcile:%s 의 범위를 끝냄" % rn, U(**{wn: 0}))
            if gh == 2 and rv == L and not iv and c["cancel_obligation"]:
                Pg("reconcile:취소 보류의 이행 — %s 에 표지를 공개" % rn, U(**{inn: 1}))
            if iv and rv == L:
                Pg("reconcile:%s 의 표지를 원장으로 승격" % rn, U(**{rn: A}))
    return o


def sinks6(s):
    gh, ghp, r1, i1, w1, r2, i2, w2, st, rl, pm, dr = s
    bad = []
    if ghp != 0 or st != 0:
        bad.append("C")
    if gh != 0 and (w1 or w2 or pm):
        bad.append("C")
    if gh == 2 and (r1 == L or r2 == L) and st == 0:
        bad.append("H4")
    if (i1 and r1 == L) or (i2 and r2 == L):
        bad.append("L1")
    return sorted(set(bad))


# ---------------------------------------------------------------------------
# 모델 7: managed task 의 취소, 역할 세션의 수명.
#   t task attempt(0 살아 있음, 1 attempt.cancelled 가 적힘). tw task 워커, ts 그 워커의 벗어난 자식, tsup 그 감독자.
#   tl 가는 중인 task 실행 요청. tc af cancel --task 의 단계(0 없음, 1 시작, 2 기록함, 3 잎을 끝냄). rep 그 명령이 낸 stopped(0 없음, 1 true, 2 false).
#   r 역할 세션의 프로세스, rs 그 벗어난 자식, rsup 그 감독자.
#   안전 T1 취소된 attempt 의 워커는 다시 뜨지 않는다.  T3 stopped:true 는 잎이 빈 뒤에만 나온다.
#   수렴: 취소된 attempt 의 잎은 빈다. 감독자가 죽은 역할 범위는 빈다.
# ---------------------------------------------------------------------------
F7 = ["t", "tw", "ts", "tsup", "tl", "tc", "rep", "r", "rs", "rsup"]
U7 = mk(F7)
INIT7 = (0, 1, 0, 1, 0, 0, 0, 1, 0, 1)
BASE7 = dict(task_gate=True, task_leaf=True, verify_empty=True, reconcile=True, role_orphan=True)


def trans7(s, c):
    t, tw, ts, tsup, tl, tc, rep, r, rs, rsup = s
    o = []
    E = lambda lab, x: o.append((lab, "env", x))
    Pg = lambda lab, x: o.append((lab, "prog", x))
    U = lambda **kw: U7(s, **kw)
    if tl == 0:
        E("af run-tasks:task 실행 요청을 냄(낡은 것일 수 있다)", U(tl=1))
    if tl == 1:
        if c["task_gate"] and t == 1:
            Pg("task 게이트:거부(attempt_cancelled)", U(tl=0))
        elif tw or ts:
            Pg("task 게이트:거부(already_running)", U(tl=0))
        elif t == 1:
            E("task 게이트 없음:실행", "T1 취소된 attempt 의 워커가 다시 뜸")
        else:
            Pg("task 게이트:통과, 워커가 task 잎에 가입", U(tw=1, tsup=1, tl=0))
    if tw:
        if ts == 0:
            E("task 워커:setsid 자식 fork", U(ts=1))
        E("crash:task 워커", U(tw=0))
    if tsup:
        E("crash:task 감독자(PDEATHSIG 로 워커 종료)", U(tsup=0, tw=0))
        if tw == 0:
            Pg("task 감독자:자식이 끝남 → 자기 잎을 끝내고 끝남", U(tsup=0, ts=0))
    if t == 0 and tc == 0:
        E("user:af cancel --task", U(tc=1))
    if tc == 1:
        Pg("cancel:lock 아래에서 attempt.cancelled 기록", U(t=1, tc=2))
    if tc == 2:
        if c["task_leaf"]:
            Pg("cancel:task 잎에 cgroup.kill", U(tw=0, ts=0, tsup=0, tc=3))
        else:
            Pg("cancel:(잎 없음) 감독자에게 신호만 요청", U(tw=(0 if tsup else tw), tsup=0, tc=3))
    if tc == 3:
        empty = tw == 0 and ts == 0
        if c["verify_empty"]:
            Pg("cancel:잎이 %s → stopped:%s" % ("비었음" if empty else "안 비었음", "true" if empty else "false"),
               U(tc=0, rep=(1 if empty else 2)))
        elif empty:
            Pg("cancel:stopped:true", U(tc=0, rep=1))
        else:
            E("cancel:확인 없이 stopped:true", "T3 잎이 비지 않았는데 stopped:true 를 냄")
    if tc != 0:
        E("crash:cancel 명령", U(tc=0))
    if c["reconcile"] and t == 1 and (tw or ts) and tc == 0:
        Pg("reconcile:취소된 attempt 의 task 잎을 끝냄", U(tw=0, ts=0, tsup=0))
    # 역할 세션
    if r:
        if rs == 0:
            E("역할 세션:setsid 자식 fork", U(rs=1))
        E("user/hold:역할 범위를 끝냄(중단은 이것 하나다)", U(r=0, rs=0, rsup=0))
    if rsup:
        E("crash:역할 감독자", U(rsup=0, r=0))
    if r == 0 and rsup == 0 and rs == 0:
        E("host:역할 세션을 다시 띄움", U(r=1, rsup=1))
    if c["role_orphan"] and rsup == 0 and (r or rs):
        Pg("reconcile:감독자가 죽은 역할 범위를 끝냄", U(r=0, rs=0))
    return o


def sinks7(s):
    t, tw, ts, tsup, tl, tc, rep, r, rs, rsup = s
    bad = []
    if tc != 0 or tl != 0:
        bad.append("C")
    if t == 1 and (tw or ts):
        bad.append("T2")
    if rsup == 0 and (r or rs):
        bad.append("C")
    return bad


# ---------------------------------------------------------------------------
# 모델 8: 범위 밖에서 run 을 위해 일하는 제어 프로세스(af continue 의 provision).
#   run L/A, intent 표지, oc 그 프로세스(0 없음, 1 일하는 중), vd 그것이 만드는 verify 디렉터리, ab 취소의 단계.
#   수렴: 취소된 run 에는 그 프로세스도 그것의 잔여물도 없다. (하네스가 깨워 주지 않아도)
# ---------------------------------------------------------------------------
F8 = ["run", "intent", "oc", "vd", "ab"]
U8 = mk(F8)
INIT8 = (L, 0, 0, 0, 0)
BASE8 = dict(control_in_scope=True, reconcile=True)


def trans8(s, c):
    run, intent, oc, vd, ab = s
    o = []
    E = lambda lab, x: o.append((lab, "env", x))
    Pg = lambda lab, x: o.append((lab, "prog", x))
    U = lambda **kw: U8(s, **kw)
    if run == L and intent == 0 and oc == 0:
        E("outside:af continue 가 게이트를 지나 control 잎에 가입하고 provision 시작"
          if c["control_in_scope"] else "outside:af continue 가 범위 밖에서 provision 시작", U(oc=1))
    if oc == 1:
        E("outside:verify 디렉터리·캐시를 만듦", U(vd=1))
        E("outside:멈춤(아무도 깨우지 않는다)", s)
        if run == L:
            E("outside:끝남", U(oc=0))
    if run == L and ab == 0:
        E("user:af abort", U(ab=1))
    if ab == 1:
        Pg("abort:표지 공개", U(intent=1, ab=2))
    if ab == 2:
        Pg("abort:범위 cgroup.kill", U(oc=(0 if c["control_in_scope"] else oc), ab=3))
    if ab == 3:
        Pg("abort:run.aborted 기록", U(run=A, ab=0))
    if ab != 0:
        E("crash:abort", U(ab=0))
    if c["reconcile"]:
        if intent == 1 and run == L and ab == 0:
            Pg("reconcile:범위를 끝내고 표지를 승격", U(run=A, oc=(0 if c["control_in_scope"] else oc)))
        if run == A and vd == 1 and (oc == 0 or not c["control_in_scope"]):
            Pg("reconcile:범위가 빈 것을 확인하고 verify 디렉터리를 지움", U(vd=0))
    return o


def sinks8(s):
    run, intent, oc, vd, ab = s
    bad = []
    if ab != 0:
        bad.append("C")
    if run == A and (oc or vd):
        bad.append("O1")
    if intent == 1 and run != A:
        bad.append("L1")
    return bad


def main():
    ok = True
    tr = "--trace" in sys.argv

    def suite(title, trans, init, base, sinks, names, props, muts, overlaps=()):
        nonlocal ok
        print("== %s ==" % title)
        ok &= report("설계(모든 장치 켬)", explore(trans, init, base, sinks), names, True, props=props)
        for kw, name in overlaps:
            ok &= report(name, explore(trans, init, dict(base, **kw), sinks), names, True)
        n = 0
        for kw, name in muts:
            good = report(name, explore(trans, init, dict(base, **kw), sinks), names, False, detail=tr)
            n += 1 if good else 0
            ok &= good
        print("변이 검출: %d / %d" % (n, len(muts)))
        print()

    suite("모델 5: 일시정지의 세대와 낡은 조정, 잎 안에서 부른 일시정지 요청", trans5, INIT5, BASE5, sinks5, F5,
          ["I7", "I1b", "R1", "C", "L1p"],
          [(dict(recheck_desired=False, recheck_empty=False), "낡은 조정이 lock 아래에서 다시 읽지 않음"),
           (dict(recheck_empty=False), "동결 해제 전에 '비었음'을 다시 확인하지 않음(desired 만 다시 읽음)"),
           (dict(req_owner_check=False), "일시정지 요청의 주인(감독자)을 확인하지 않음"),
           (dict(req_gc=False), "주인이 죽은 일시정지 요청을 지우지 않음"),
           (dict(sup_handles_req=False), "감독자가 일시정지 요청을 보지 않음")])
    suite("모델 6: 보류(취소 보류의 이행, 전체 보류와 genesis, 역할 세션)", trans6, INIT6, BASE6, sinks6, F6,
          ["H1", "H2", "H4", "H5", "C", "L1"],
          [(dict(start_reads_hold=False), "af start 의 최종 확인이 보류를 읽지 않음"),
           (dict(drain=False), "보류 명령이 저장소 lock 을 거치지 않음"),
           (dict(spawn_gate=False), "실행 게이트가 보류를 보지 않음"),
           (dict(role_gate=False), "역할 게이트가 보류를 보지 않음"),
           (dict(clear_guard=False), "hold --clear 가 미이행 취소를 확인하지 않음"),
           (dict(cancel_obligation=False), "조정이 취소 보류를 이행하지 않음(일시정지처럼 복구)"),
           (dict(reconcile_anyone=False), "조정을 보류 명령만 함")])
    suite("모델 7: managed task 의 취소와 역할 세션", trans7, INIT7, BASE7, sinks7, F7,
          ["T1", "T2", "T3", "C"],
          [(dict(task_gate=False), "task 게이트가 attempt.cancelled 를 보지 않음"),
           (dict(task_leaf=False, reconcile=False), "task 잎 없음(기준 코드: 감독자에게 신호만 요청)"),
           (dict(task_leaf=False, verify_empty=False), "잎 없이, 빈 것을 확인하지 않고 stopped:true"),
           (dict(reconcile=False), "취소된 task 잎의 조정 없음(cancel 명령이 기록 뒤에 죽으면 남는다)"),
           (dict(role_orphan=False), "감독자가 죽은 역할 범위를 끝내지 않음")])
    suite("모델 8: 범위 밖의 제어 프로세스", trans8, INIT8, BASE8, sinks8, F8,
          ["O1", "C", "L1"],
          [(dict(control_in_scope=False), "제어 프로세스가 범위에 들어가지 않음(5판까지의 명세)"),
           (dict(reconcile=False), "조정 없음")])
    print("결과: %s" % ("기대대로" if ok else "기대와 다른 항목 있음"))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
