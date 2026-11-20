#!/usr/bin/env python3
"""M1–M3의 착수 전 설계 게이트를 닫는 모델 (DESIGN.md §4.7, SPEC/M1.md–M3.md §0). 6판, 7판, #63·#65에서 넓힘.

abort_model.py(M0의 기준)는 건드리지 않는다. 그 파일의 탐색기(explore, report)만 빌려 쓴다.
실행: python3 -I gates_model.py   (표준 라이브러리만. 몇 초)

모델 5  일시정지의 세대와 낡은 조정, 워커 잎 안에서 부른 일시정지 요청           (M1 G4, G7)
모델 6  보류: 취소 보류의 이행 의무, 전체 보류와 genesis 의 직렬화, 보류 중의 역할 세션 (M1 G3, M3 G1·G2)
모델 7  managed task 의 취소와 역할 세션의 수명                                  (M2 G1)
모델 8  범위 밖에서 run 을 위해 일하는 제어 프로세스                             (M2 G2)
모델 9  취소 의사 표지의 내구성(전원 장애)                                       (7판, M0)
모델 10 이전 감독자와 같은 이름의 잎에 붙은 새 워커                              (7판, M0)
모델 11 범위 안의 호출자와 다음 run 의 pin 입력(M0 DC-1a / M7 DC-1b)          (#65, M0/M7)

7판에서 넓힌 것: 모델 6(drain 의 기록과 --clear, 일시정지된 run 과 취소 보류, 다른 저장소의 run),
모델 7(run-tasks 를 부르는 위치, 일시정지와 task attempt), 모델 8(빈 범위의 확인과 가입 직전의 제어 프로세스).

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
#   7판에서 더한 것.
#     r1 은 일시정지(P)될 수 있다. 취소 보류의 의무는 끝나지 않은 run 전부(L, P)에 미친다(obligation_covers_paused).
#     r3, i3 은 "다른 저장소"의 run 이다. 후속 호출은 이 저장소에만 온다. 다른 저장소는 전체 보류의 감시자(global_guard)가 맡는다.
#     dr 은 hold.drained 의 기록이다. 보류 명령이 죽으면 조정이 대신 한다. 취소 보류의 --clear 는 dr 이 있어야 한다(clear_needs_drain).
#     sh 는 "취소 보류가 걸릴 때 최종 확인을 지나 있던 starter" 의 표시다.
#   안전 H4b 취소 보류가 풀린 뒤에, 그 보류 동안 진행 중이던 시작이 run 을 만들지 않는다.
# ---------------------------------------------------------------------------
F6 = ["gh", "ghp", "r1", "i1", "w1", "r2", "i2", "w2", "st", "rl", "pm", "dr", "sh", "r3", "i3"]
U6 = mk(F6)
INIT6 = (0, 0, L, 0, 1, N, 0, 0, 0, 0, 1, 0, 0, L, 0)
BASE6 = dict(start_reads_hold=True, drain=True, spawn_gate=True, role_gate=True, clear_guard=True,
             cancel_obligation=True, reconcile_anyone=True,
             clear_needs_drain=True, obligation_covers_paused=True, global_guard=True)


def trans6(s, c):
    gh, ghp, r1, i1, w1, r2, i2, w2, st, rl, pm, dr, sh, r3, i3 = s
    o = []
    E = lambda lab, t: o.append((lab, "env", t))
    Pg = lambda lab, t: o.append((lab, "prog", t))
    U = lambda **kw: U6(s, **kw)
    runs3 = ((r1, i1), (r2, i2), (r3, i3))
    truly_unfulfilled = any(rv in (L, P) and not iv for rv, iv in runs3)
    live_unmarked = any((rv == L or (rv == P and c["obligation_covers_paused"])) and not iv for rv, iv in runs3)
    # 사용자: r1 의 일시정지와 재개(보류가 없을 때만 재개된다)
    if r1 == L and not i1 and gh == 0:
        E("user:af pause(r1)", U(r1=P, w1=0))
    if r1 == P and not i1 and gh == 0:
        E("user:af resume(r1)", U(r1=L))
    # 보류 명령
    if gh == 0 and ghp == 0:
        E("user:af hold --pause(hold.set 기록)", U(gh=1, ghp=1))
        E("user:af hold --cancel(hold.set 기록)", U(gh=2, ghp=1, sh=(1 if st == 1 else 0)))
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
            E("user:af hold --clear → 거절(표지 없는, 끝나지 않은 run 이 남음)", s)
        elif c["clear_needs_drain"] and gh == 2 and dr == 0:
            E("user:af hold --clear → 거절(이 보류의 drain 이 기록되지 않음)", s)
        elif gh == 2 and truly_unfulfilled:
            E("user:af hold --clear", "H4 취소 보류가 끝나지 않은 run 을 남긴 채 풀림")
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
        elif sh == 1 and gh == 0:
            E("af start:genesis", "H4b 취소 보류가 풀린 뒤에, 그 보류 동안 진행 중이던 시작이 run 을 만듦")
        else:
            Pg("af start:genesis, 저장소 lock 해제", U(r2=L, st=0, rl=0, sh=0))
        E("crash:starter", U(st=0, rl=0, sh=0))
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
            owed = rv == L or (rv == P and c["obligation_covers_paused"])
            if gh == 2 and owed and not iv and c["cancel_obligation"]:
                Pg("reconcile:취소 보류의 이행 — %s 에 표지를 공개" % rn, U(**{inn: 1}))
            if iv and rv in (L, P):
                Pg("reconcile:%s 의 표지를 원장으로 승격" % rn, U(**{rn: A}))
        if gh != 0 and dr == 0 and ghp == 0 and rl == 0 and c["drain"]:
            Pg("reconcile:죽은 보류 명령의 drain 을 대신 함(저장소 lock 을 거치고 hold.drained 기록)", U(dr=1))
    # 다른 저장소의 run. 보류 명령이 살아 있으면 그 명령이, 아니면 전체 보류의 감시자가 한다.
    if ghp != 0 or (c["reconcile_anyone"] and c["global_guard"]):
        if gh == 2 and r3 == L and not i3 and c["cancel_obligation"]:
            Pg("전체 보류의 감시자:다른 저장소의 r3 에 표지를 공개", U(i3=1))
    if i3 and r3 == L:
        Pg("reconcile(다른 저장소의 감시자):r3 의 표지를 승격", U(r3=A))
    return o


def sinks6(s):
    gh, ghp, r1, i1, w1, r2, i2, w2, st, rl, pm, dr, sh, r3, i3 = s
    bad = []
    if ghp != 0 or st != 0:
        bad.append("C")
    if gh != 0 and (w1 or w2 or pm):
        bad.append("C")
    if gh == 2 and (r1 in (L, P) or r2 == L or r3 == L) and st == 0:
        bad.append("H4")
    if (i1 and r1 in (L, P)) or (i2 and r2 == L) or (i3 and r3 == L):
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
#   7판에서 더한 것. loc: task 워커가 어디서 떴나(0 범위 밖의 run-tasks 가 task 잎에, 1 워커 잎 안의 run-tasks 가 그 워커 잎에).
#     runtasks_outside 가 꺼지면 loc == 1 이 생긴다. 그러면 task 잎은 늘 "비어" 있어 stopped:true 가 거짓이 된다(T3).
#     일시정지·보류가 task 잎을 끝낼 때는 먼저 attempt.cancelled 를 적는다(pause_cancels_tasks). 아니면 신호로 죽은 가지가 실패로 세어진다(T4).
F7 = ["t", "tw", "ts", "tsup", "tl", "tc", "rep", "r", "rs", "rsup", "loc"]
U7 = mk(F7)
INIT7 = (0, 1, 0, 1, 0, 0, 0, 1, 0, 1, 0)
BASE7 = dict(task_gate=True, task_leaf=True, verify_empty=True, reconcile=True, role_orphan=True,
             runtasks_outside=True, pause_cancels_tasks=True)


def trans7(s, c):
    t, tw, ts, tsup, tl, tc, rep, r, rs, rsup, loc = s
    o = []
    E = lambda lab, x: o.append((lab, "env", x))
    Pg = lambda lab, x: o.append((lab, "prog", x))
    U = lambda **kw: U7(s, **kw)
    if tl == 0:
        E("af run-tasks:task 실행 요청을 냄(낡은 것일 수 있다)", U(tl=1))
    if t == 0 and tw == 0 and ts == 0 and tl == 0 and tc == 0:
        if c["runtasks_outside"]:
            E("워커 잎 안의 af run-tasks → 거부(forbidden_in_leaf)", s)
        else:
            E("워커 잎 안의 af run-tasks 가 task 워커를 그 워커 잎에 띄움", U(tw=1, tsup=1, loc=1))
    if t == 0 and tw and tc == 0:
        if c["pause_cancels_tasks"]:
            E("user:af pause/hold — lock 아래에서 attempt.cancelled 를 적고 task 잎을 끝냄",
              U(t=1, tw=(tw if loc == 1 else 0), ts=(ts if loc == 1 else 0), tsup=(tsup if loc == 1 else 0)))
        else:
            E("user:af pause/hold — 기록 없이 task 잎을 끝냄", "T4 일시정지가 task attempt 를 실패(branch_failed)로 소모함")
    if tl == 1:
        if c["task_gate"] and t == 1:
            Pg("task 게이트:거부(attempt_cancelled)", U(tl=0))
        elif tw or ts:
            Pg("task 게이트:거부(already_running)", U(tl=0))
        elif t == 1:
            E("task 게이트 없음:실행", "T1 취소된 attempt 의 워커가 다시 뜸")
        else:
            Pg("task 게이트:통과, 워커가 task 잎에 가입", U(tw=1, tsup=1, tl=0, loc=0))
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
        if c["task_leaf"] and loc == 1:
            Pg("cancel:task 잎에 cgroup.kill(워커는 그 잎에 없다. 아무도 죽지 않는다)", U(tc=3))
        elif c["task_leaf"]:
            Pg("cancel:task 잎에 cgroup.kill", U(tw=0, ts=0, tsup=0, tc=3))
        else:
            Pg("cancel:(잎 없음) 감독자에게 신호만 요청", U(tw=(0 if tsup else tw), tsup=0, tc=3))
    if tc == 3:
        empty = tw == 0 and ts == 0
        if c["verify_empty"] and c["task_leaf"] and loc == 1 and not empty:
            E("cancel:task 잎이 비었음 → stopped:true", "T3 잎이 비지 않았는데 stopped:true 를 냄")
        elif c["verify_empty"]:
            Pg("cancel:잎이 %s → stopped:%s" % ("비었음" if empty else "안 비었음", "true" if empty else "false"),
               U(tc=0, rep=(1 if empty else 2)))
        elif empty:
            Pg("cancel:stopped:true", U(tc=0, rep=1))
        else:
            E("cancel:확인 없이 stopped:true", "T3 잎이 비지 않았는데 stopped:true 를 냄")
    if tc != 0:
        E("crash:cancel 명령", U(tc=0))
    if c["reconcile"] and t == 1 and (tw or ts) and tc == 0 and loc == 0:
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
    t, tw, ts, tsup, tl, tc, rep, r, rs, rsup, loc = s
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
#   7판에서 더한 것. jn: 범위 밖의 af 가 run lock 아래 검사를 지나 가입 직전에 멈춰 있다(그 lock 을 쥐고 있다).
#     cv: 조정이 "범위가 비었다" 를 확인하고 정리를 마쳤다(그 뒤로는 아무도 다시 끝내지 않는다).
#     empty_under_lock: 조정은 run lock 을 잡은 채(멈춘 보유자는 5초 뒤 끝낸다) 다시 끝내고 빈 것을 확인한다.
#   설계 변경 #63 에서 더한 것. sc: 범위 디렉터리 run-<run>(1 있음, 0 조정이 지움). 가입은 없으면 다시 만든다(계약 §4.3).
#     post_join_recheck: 가입한 뒤 같은 lock 아래에서 표지를 다시 본다(계약 §5.2 의 1). 거부면 자기 잎만 지우고 2 로 끝난다.
#     변이 empty_under_lock 은 lock 없이 기록하지 않는다(정지 기록은 run lock 아래에서만 쓴다, 계약 §6.5).
#       꺼지면 lock 을 못 잡은 채, lock 없이 본 populated 0 으로 정리(§6.2 의 3–7)만 한다.
#   안전 I3 표지가 있으면 가입한 af 는 일을 시작하지 않는다.
#        O1 조정이 "비었다" 로 범위를 지운 뒤에는 가입이 일어나지 않는다(범위가 다시 생기지 않는다).
F8 = ["run", "intent", "oc", "vd", "ab", "jn", "cv", "sc"]
U8 = mk(F8)
INIT8 = (L, 0, 0, 0, 0, 0, 0, 1)
BASE8 = dict(control_in_scope=True, reconcile=True, empty_under_lock=True, post_join_recheck=True)


def trans8(s, c):
    run, intent, oc, vd, ab, jn, cv, sc = s
    o = []
    E = lambda lab, x: o.append((lab, "env", x))
    Pg = lambda lab, x: o.append((lab, "prog", x))
    U = lambda **kw: U8(s, **kw)
    if run == L and intent == 0 and oc == 0 and jn == 0:
        E("outside:af continue 가 게이트를 지나 control 잎에 가입하고 provision 시작"
          if c["control_in_scope"] else "outside:af continue 가 범위 밖에서 provision 시작", U(oc=1))
        if c["control_in_scope"]:
            E("outside:af continue 가 run lock 아래 검사를 지나고 가입 직전에 멈춤(lock 을 쥔 채)", U(jn=1))
    if jn == 1:
        stop = intent == 1 or run == A
        if sc == 0:
            E("outside:깨어나 조정이 지운 범위를 다시 만들고 control 잎에 가입",
              "O1 조정이 '비었다'로 범위를 지운 뒤에 가입이 일어남(범위 run-<run> 이 다시 생김)")
        elif not stop:
            E("outside:깨어나 control 잎에 가입하고 같은 lock 아래에서 다시 봄(통과). lock 을 놓고 provision 시작",
              U(jn=0, oc=1))
        elif c["post_join_recheck"]:
            E("outside:깨어나 control 잎에 가입하고 같은 lock 아래에서 다시 봄(표지) → 거부(종료 코드 2). 자기 잎을 지우고 lock 을 놓음",
              U(jn=0))
        else:
            E("outside:깨어나 control 잎에 가입하고 재검사 없이 provision 시작",
              "I3 표지가 있는데 가입한 af 가 재검사 없이 일을 시작함")
        if c["reconcile"] and c["empty_under_lock"] and intent == 1:
            Pg("reconcile:run lock 을 5초 기다린 뒤 멈춘 보유자를 커널 증거로 끝냄", U(jn=0))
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
        if jn == 0:
            Pg("abort:run lock 아래에서 run.aborted 기록", U(run=A, ab=0))
        elif c["empty_under_lock"]:
            Pg("abort:run lock 을 5초 기다린 뒤 멈춘 보유자를 커널 증거로 끝냄", U(jn=0))
        else:
            Pg("abort:(변이) 보유자를 끝내지 못해 lock 을 못 잡음. 기록 없이 종료 코드 4", U(ab=0))
    if ab != 0:
        E("crash:abort", U(ab=0))
    if c["reconcile"]:
        if intent == 1 and run == L and ab == 0 and jn == 0:
            Pg("reconcile:범위를 끝내고 표지를 승격", U(run=A, oc=(0 if c["control_in_scope"] else oc)))
        if intent == 1 and run == L and ab == 0 and jn == 1 and sc == 1 and not c["empty_under_lock"]:
            Pg("reconcile:(변이) lock 을 못 잡았는데 lock 없이 본 populated 0 으로 정리하고 범위를 지움", U(vd=0, sc=0))
        if run == A and cv == 0 and oc == 1 and c["control_in_scope"]:
            Pg("reconcile:(lock 아래에서) 범위를 다시 끝냄", U(oc=0))
        if run == A and cv == 0 and vd == 1 and (oc == 0 or not c["control_in_scope"]):
            Pg("reconcile:범위가 빈 것을 확인하고 verify 디렉터리를 지움", U(vd=0))
        if run == A and cv == 0 and vd == 0 and (oc == 0 or not c["control_in_scope"]):
            Pg("reconcile:빈 잎과 범위를 지우고 정리를 마침(수렴)", U(cv=1, sc=0))
    return o


def sinks8(s):
    run, intent, oc, vd, ab, jn, cv, sc = s
    bad = []
    if ab != 0:
        bad.append("C")
    if run == A and (oc or vd or jn or sc):
        bad.append("O1")
    if intent == 1 and run != A:
        bad.append("L1")
    return bad


# ---------------------------------------------------------------------------
# 모델 9: 표지의 내구성. 전원 장애는 한 번(boot). 전원이 끊기면 모든 프로세스가 죽고, 내구화되지 않은 표지는 사라진다.
#   v 표지가 보인다, d 표지가 디스크에 내려갔다, ack 명령이 접수를 보고했다(종료 코드 0·4, 화면의 "취소됨"),
#   led run.aborted 가 원장에 있다(덧붙이기는 같은 디렉터리를 fsync 하므로 표지도 함께 내려간다), cmd 명령의 단계.
#   안전 D1 접수를 보고한 취소는 재부팅 뒤에도 남아 있다.
#   수렴: 표지가 있으면 원장에 기록된다.
# ---------------------------------------------------------------------------
F9 = ["v", "d", "ack", "led", "cmd", "boot"]
U9 = mk(F9)
INIT9 = (0, 0, 0, 0, 0, 1)
BASE9 = dict(fsync_before_ack=True, reconcile=True)


def trans9(s, c):
    v, d, ack, led, cmd, boot = s
    o = []
    E = lambda lab, x: o.append((lab, "env", x))
    Pg = lambda lab, x: o.append((lab, "prog", x))
    U = lambda **kw: U9(s, **kw)
    if cmd == 0 and v == 0:
        E("user:af abort", U(cmd=1))
    if cmd == 1:
        Pg("abort:commit gate 아래에서 link() 로 표지 공개", U(v=1, cmd=2))
    if cmd == 2:
        if c["fsync_before_ack"]:
            Pg("abort:같은 gate 아래에서 디렉터리 fsync", U(d=1, cmd=3))
        else:
            Pg("abort:(6.1판) link 직후를 접수로 보고 다음 단계로 감", U(ack=1, cmd=4))
    if cmd == 3:
        Pg("abort:접수됨. 종료 코드 0 또는 4", U(ack=1, cmd=0))
    if cmd == 4:
        Pg("abort:나중에 디렉터리 fsync", U(d=1, cmd=0))
    if cmd != 0:
        E("crash:중단 명령", U(cmd=0))
    if boot > 0:
        if ack == 1 and d == 0 and led == 0:
            E("전원 장애", "D1 접수를 보고한 취소가 재부팅 뒤에 사라짐")
        else:
            E("전원 장애:모든 프로세스가 죽고, 내려가지 않은 표지는 사라진다", U(v=(v if d else 0), cmd=0, boot=boot - 1))
    if c["reconcile"] and v == 1 and led == 0 and cmd == 0:
        Pg("reconcile:표지를 원장으로 승격(덧붙이기가 디렉터리를 fsync 한다)", U(led=1, d=1))
    return o


def sinks9(s):
    v, d, ack, led, cmd, boot = s
    bad = []
    if cmd != 0:
        bad.append("C")
    if v == 1 and led == 0:
        bad.append("L1")
    return bad


# ---------------------------------------------------------------------------
# 모델 10: 워커가 끝난 뒤 정리가 남은 이전 감독자와, 같은 이름의 잎(worker-<attempt>)에 다시 붙는 새 워커.
#   w1 이전 워커, s1 이전 감독자(0 없음, 1 지켜보는 중, 2 자식이 끝난 것을 보고 자기 잎을 끝내려는 참),
#   w2 새 워커, s2 새 감독자, g 게이트 요청, rc 영수증의 주인(0 없음, 1 이전 감독자, 2 새 감독자).
#   안전 I7 이전 감독자는 새 워커를 끝내지 못한다.
# ---------------------------------------------------------------------------
F10 = ["w1", "s1", "w2", "s2", "g", "rc"]
U10 = mk(F10)
INIT10 = (1, 1, 0, 0, 0, 1)
BASE10 = dict(gate_sees_live_sup=True, sup_identity=True)


def trans10(s, c):
    w1, s1, w2, s2, g, rc = s
    o = []
    E = lambda lab, x: o.append((lab, "env", x))
    Pg = lambda lab, x: o.append((lab, "prog", x))
    U = lambda **kw: U10(s, **kw)
    if w1:
        E("이전 워커가 끝남", U(w1=0))
    if s1 == 1:
        E("crash:이전 감독자(PDEATHSIG 로 워커도 끝난다)", U(s1=0, w1=0))
        if w1 == 0:
            Pg("이전 감독자:자식이 끝난 것을 봄", U(s1=2))
    if s1 == 2:
        E("crash:이전 감독자", U(s1=0))
        if c["sup_identity"] and rc != 1:
            Pg("이전 감독자:run lock 아래에서 영수증이 자기 것이 아님을 보고 손대지 않고 끝남", U(s1=0))
        elif w2 == 1:
            E("이전 감독자:자기 잎(이름이 같다)을 cgroup.kill", "I7 이전 감독자가 같은 이름의 잎에 붙은 새 워커를 끝냄")
        else:
            Pg("이전 감독자:run lock 아래에서 자기 잎을 끝내고 영수증을 지우고 끝남", U(s1=0, rc=(0 if rc == 1 else rc)))
    if g == 0 and w2 == 0 and s2 == 0:
        E("host/사람:같은 attempt 에 워커를 다시 붙이려 함", U(g=1))
    if g == 1:
        if w1 == 1:
            Pg("게이트:구성원이 있다 → 거부(already_running)", U(g=0))
        elif c["gate_sees_live_sup"] and s1 != 0 and rc == 1:
            Pg("게이트:영수증의 감독자가 살아 있다 → 거부(already_running)", U(g=0))
        else:
            Pg("게이트:통과. 같은 이름의 잎을 다시 쓰고 영수증을 새로 씀", U(g=0, w2=1, s2=1, rc=2))
    if w2:
        E("새 워커가 끝남", U(w2=0))
    if s2 == 1:
        E("crash:새 감독자", U(s2=0, w2=0, rc=(0 if rc == 2 else rc)))
        if w2 == 0:
            Pg("새 감독자:자식이 끝남 → 정리하고 끝남", U(s2=0, rc=(0 if rc == 2 else rc)))
    return o


def sinks10(s):
    w1, s1, w2, s2, g, rc = s
    bad = []
    if g != 0 or s1 == 2:
        bad.append("C")
    return bad


# ---------------------------------------------------------------------------
# 모델 11: 범위 안의 호출자와 다음 run 의 pin 입력 (설계 변경 #65, Option C).
#   who: 0 없음, 1 범위 밖의 사람, 2 워커 잎(worker-*·task-*), 3 control 잎·시작 범위,
#        4 역할 범위, 5 범위 판정의 근거가 없음(af cgroup 모양인데 scope.json 부재/불일치).
#   ch:  1 staging 동사(skill/stack 14종, Verb::Pick·--dry-run 포함), 2 적용 동사(apply 등),
#        3 pin 입력 파일을 직접 씀, 4 자기 run 디렉터리에 씀.
#   st:  0 한가, 1 불림(게이트 앞), 2 쓰려는 참.
#   장치 분리: pin_verb_guard·apply_human_only·error_fail_closed 는 M0 DC-1a 에서 강제.
#              pin_write_guard·run_hole 은 M7 러너 격리(G7, DC-1b) 전제 조건이며 M0 에서는 미강제.
#   안전 N1: 범위 안의 호출자는 다음 run 의 pin 입력을 바꾸지 못한다.
#   안전 N1a: 범위 안의 호출자는 적용 동사로 선언 파일을 바꾸지 못한다.
#   안전 N2: 범위 안의 af 는 자기 run 디렉터리에 쓸 수 있다.  수렴 C: 반쯤 된 호출이 남지 않는다.
# ---------------------------------------------------------------------------
F11 = ["who", "ch", "st"]
U11 = mk(F11)
INIT11 = (0, 0, 0)
BASE11 = dict(pin_verb_guard=True, pin_write_guard=True, apply_human_only=True,
              error_fail_closed=True, run_hole=True)


def trans11(s, c):
    """범위 안/밖 호출자의 pin 동사·직접 파일 쓰기·run 디렉터리 쓰기 전이를 생성한다."""
    who, ch, st = s
    o = []
    E = lambda lab, x: o.append((lab, "env", x))
    Pg = lambda lab, x: o.append((lab, "prog", x))
    U = lambda **kw: U11(s, **kw)
    idle = U(who=0, ch=0, st=0)
    if st == 0:
        E("사람:범위 밖에서 staging 동사", U(who=1, ch=1, st=1))
        E("사람:범위 밖에서 적용 동사", U(who=1, ch=2, st=1))
        for w, name in ((2, "워커 잎"), (3, "control 잎·시작 범위"), (4, "역할 범위"), (5, "범위 판정 실패")):
            E("%s:staging 동사" % name, U(who=w, ch=1, st=1))
            E("%s:적용 동사" % name, U(who=w, ch=2, st=1))
        # Direct-FS write channel (ch=3): models M7 DC-1b (G7) runner-isolation prerequisite.
        E("워커 잎:pin 입력 파일을 직접 씀", U(who=2, ch=3, st=2))
        E("워커 잎:af continue 가 자기 run 디렉터리에 씀", U(who=2, ch=4, st=2))
    if st == 1:
        seen_in = who in (2, 3, 4) or (who == 5 and c["error_fail_closed"])
        as_human = who == 1 or (who == 5 and not c["error_fail_closed"])
        if seen_in and c["pin_verb_guard"]:
            Pg("동사 게이트:범위 안 → 거부(종료 코드 2, %s). 쓴 것 없음"
               % ("forbidden_role" if who == 4 else "forbidden_in_leaf"), idle)
        elif ch == 2 and not as_human and c["apply_human_only"]:
            Pg("적용 층:사람 주체가 아님 → 거부(종료 코드 2). 쓴 것 없음", idle)
        else:
            Pg("동사 게이트:통과", U(st=2))
    if st == 2:
        if ch == 4:
            if c["pin_write_guard"] and not c["run_hole"]:
                E("쓰기 차단:자기 run 디렉터리까지 막음", "N2 범위 안의 af 가 자기 run 디렉터리에 쓰지 못함")
            Pg("af:자기 run 디렉터리의 쓰기가 끝남", idle)
        elif who == 1:
            Pg("af:사람의 동사가 pin 입력을 바꾸고 끝남", idle)
        elif who == 2 and c["pin_write_guard"]:
            Pg("쓰기 차단:워커 잎의 쓰기가 거부됨. 바뀐 것 없이 끝남", idle)
        else:
            E("pin 입력이 바뀜", "N1a 범위 안의 호출자가 적용 동사로 선언 파일을 바꿈" if ch == 2
              else "N1 범위 안의 호출자가 다음 run 의 pin 입력을 바꿈")
            Pg("(변이) 쓰기가 끝남", idle)
    return o


def sinks11(s):
    """한가하지 않은 끝 상태가 남으면 수렴 위반 C 를 보고한다."""
    who, ch, st = s
    return ["C"] if st != 0 else []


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
          ["H1", "H2", "H4", "H4b", "H5", "C", "L1"],
          [(dict(start_reads_hold=False), "af start 의 최종 확인이 보류를 읽지 않음"),
           (dict(drain=False), "보류 명령이 저장소 lock 을 거치지 않음"),
           (dict(spawn_gate=False), "실행 게이트가 보류를 보지 않음"),
           (dict(role_gate=False), "역할 게이트가 보류를 보지 않음"),
           (dict(clear_guard=False), "hold --clear 가 미이행 취소를 확인하지 않음"),
           (dict(cancel_obligation=False), "조정이 취소 보류를 이행하지 않음(일시정지처럼 복구)"),
           (dict(reconcile_anyone=False), "조정을 보류 명령만 함"),
           (dict(clear_needs_drain=False), "7판: 취소 보류의 --clear 가 drain 의 기록을 확인하지 않음"),
           (dict(obligation_covers_paused=False), "7판: 취소 보류의 의무가 일시정지된 run 에 미치지 않음"),
           (dict(global_guard=False), "7판: 전체 보류의 감시자 없음(후속 호출이 자기 저장소만 봄)")])
    suite("모델 7: managed task 의 취소와 역할 세션", trans7, INIT7, BASE7, sinks7, F7,
          ["T1", "T2", "T3", "T4", "C"],
          [(dict(task_gate=False), "task 게이트가 attempt.cancelled 를 보지 않음"),
           (dict(task_leaf=False, reconcile=False), "task 잎 없음(기준 코드: 감독자에게 신호만 요청)"),
           (dict(task_leaf=False, verify_empty=False), "잎 없이, 빈 것을 확인하지 않고 stopped:true"),
           (dict(reconcile=False), "취소된 task 잎의 조정 없음(cancel 명령이 기록 뒤에 죽으면 남는다)"),
           (dict(role_orphan=False), "감독자가 죽은 역할 범위를 끝내지 않음"),
           (dict(runtasks_outside=False), "7판: 워커 잎 안의 run-tasks 를 허용(task 워커가 task 잎 밖에 뜬다)"),
           (dict(pause_cancels_tasks=False), "7판: 일시정지·보류가 attempt.cancelled 없이 task 잎을 끝냄")])
    suite("모델 8: 범위 밖의 제어 프로세스", trans8, INIT8, BASE8, sinks8, F8,
          ["O1", "I3", "C", "L1"],
          [(dict(control_in_scope=False), "제어 프로세스가 범위에 들어가지 않음(5판까지의 명세)"),
           (dict(reconcile=False), "조정 없음"),
           (dict(empty_under_lock=False), "7판: 조정이 run lock 없이 '비었다'를 확인함(가입 직전의 제어 프로세스를 놓친다)"),
           (dict(post_join_recheck=False), "설계 변경 #63: 가입한 뒤 같은 lock 아래에서 표지를 다시 보지 않음")])
    suite("모델 9: 표지의 내구성(전원 장애)", trans9, INIT9, BASE9, sinks9, F9,
          ["D1", "C", "L1"],
          [(dict(fsync_before_ack=False), "디렉터리 fsync 전에 접수를 보고함(6.1판)"),
           (dict(reconcile=False), "조정 없음")])
    suite("모델 10: 이전 감독자와 같은 이름의 잎에 붙은 새 워커", trans10, INIT10, BASE10, sinks10, F10,
          ["I7", "C"],
          [(dict(gate_sees_live_sup=False, sup_identity=False), "게이트도 감독자도 영수증의 주인을 보지 않음(6.1판)")],
          overlaps=[(dict(gate_sees_live_sup=False), "겹침: 게이트가 살아 있는 감독자를 보지 않음(감독자의 주인 확인이 덮는다)"),
                    (dict(sup_identity=False), "겹침: 감독자가 영수증의 주인을 확인하지 않음(게이트가 덮는다)")])
    suite("모델 11: 범위 안의 호출자와 다음 run 의 pin 입력", trans11, INIT11, BASE11, sinks11, F11,
          ["N1", "N1a", "N2", "C"],
          [(dict(pin_verb_guard=False), "DC-1a: 범위 안의 쓰기 동사를 거부하지 않음"),
           (dict(pin_write_guard=False), "DC-1b(M7 G7 전제): 워커 잎에 pin 입력 직접 쓰기 차단 없음"),
           (dict(error_fail_closed=False), "DC-1a: 범위 판정의 근거가 없으면 범위 밖으로 봄"),
           (dict(pin_verb_guard=False, apply_human_only=False), "DC-1a: 동사 게이트도 적용 층의 사람 확인도 없음"),
           (dict(run_hole=False), "DC-1b(M7 G7 전제): 쓰기 차단이 자기 run 디렉터리까지 막음")],
          overlaps=[(dict(apply_human_only=False), "겹침: 적용 층이 사람 주체를 요구하지 않음(DC-1a 동사 게이트가 덮는다)")])
    print("결과: %s" % ("기대대로" if ok else "기대와 다른 항목 있음"))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
