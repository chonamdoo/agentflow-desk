#!/usr/bin/env python3
"""중단·일시정지·재개의 전수 상태 탐색 모델 (DESIGN.md §4.7, SPEC/M0.md §2). 6.1판, 7판에서 넓힘.

TLC가 이 환경에 없어서 Python BFS로 쓴다. 모델 호출·네트워크 없음.
실행: python3 -I abort_model.py   (표준 라이브러리만. 몇 분 걸린다)

모델 1 (run 단위). 행위자와 상태
  원장      run(L 진행, P 일시정지, A 취소, D 완료), att(세션 task의 최신 attempt. genesis가 1),
            intent(lock 없이 공개하는 취소 의사 표지. 취소의 접수점이다), dc(변이 전용: run.done 을 쓰려고 표지 확인을 지난 채 rename 전)
  실행 범위 worker, sup(감독자), stray(setsid로 벗어난 자식), gate(범위 밖 af가 만든 verify 잎),
            adm(잎에 가입했으나 아직 exec 승인 전인 자식), frozen(0, 1 썼음, 2 동결됨), res(잔여물)
  lock      0 없음, 1 중단 명령, 2 워커가 부른 af(범위 안), 3 범위 밖의 af(멈출 수 있다), 4 실행 게이트(감독자)
  중단 명령 ck(1 취소, 2 일시정지, 3 워커 잎 안에서 부른 취소), pc(단계), guard(감시자)
  조정      rk(낡은 조정: 1 paused 를 읽고 범위 종료를 하려는 참, 2 고아 잎을 보고 끝내려는 참)
  호스트    host, hosted, launch(가는 중인 실행 요청의 attempt), oc(범위 밖에서 돈 af continue가 provision 중)
  의무      want(1 사용자가 취소를 원함, 2 일시정지를 원함)

전이는 env(사용자, 고장, 호스트·워커의 동작)와 prog(중단 명령·조정·커널·감독자·게이트의 다음 단계, 재시도) 둘이다.
공정성 가정 (활성 성질은 이 가정 아래에서만 말한다)
  F1 고장과 사용자 조작은 언젠가 멈춘다(활성은 prog 전이만의 그래프에서 판정한다).
  F2 (진행 가정) 고장이 멈춘 뒤, 정리가 남은 저장소에서 af 호출이 한 번 온다(lock 을 잡는 아무 동사, OS 타이머,
     데스크톱의 주기 호출, 헤드리스 호스트의 상시 타이머). 그 호출은 스스로 끝내지 못하면 감시자를 떼어 인계한다(후속 호출 한 번이면 충분하다).
     이 가정이 성립하지 않고 중단 명령·감시자·감독자가 모두 죽으면 수렴하지 않는다. 이것은 고장 모델의 밖이고,
     아래 "후속 호출 없음" 설정이 그 반례를 보인다. 그때의 약속은 "보인다, af reconcile 한 번으로 끝난다" 다.
  F3 취소를 낸 쪽은 표지가 공개될 때까지 다시 낸다(표지 뒤에는 재시도가 필요 없다).
  F4 호스트가 떠 있으면, 워커 없는 살아 있는 run에 워커 붙이기를 언젠가 다시 시도한다.
  F5 커널: 동결은 언젠가 걸리고, cgroup.kill은 끝나고, 죽은 프로세스의 flock은 풀린다.
  재시도(F3, F4)는 다른 prog 전이가 없을 때만 켠다.
검사
  안전
    I1  정지(run.aborted·run.paused)가 원장에 적힌 뒤 실행 범위에 새 프로세스가 들어오지 않는다.
    I1b 정지가 적힌 뒤 범위 안의 프로세스가 fork 하지 못한다.
    I2  낡은 attempt로 낸 실행 요청은 워커가 되지 못한다.
    I3  게이트는 표지를 본 뒤에는 exec 를 승인하지 않는다.
    I4  게이트의 거부(busy 포함)는 실패 기록을 만들지 않는다.
    I5  워커는 run 하나에 둘 이상 뜨지 않는다.
    I6  aborted 와 done 은 끝 상태다.
    I7  낡은 조정은 살아 있는 run 의 워커를 끝내지 못한다.
    I10 표지가 공개된 뒤에는 run.done 이 커밋되지 않는다(접수된 취소가 뒤집히지 않는다).
  수렴 C: prog 전이만으로 닿는 끝 상태에 반쯤 된 것이 없다. prog 그래프에 순환이 없다.
  활성(끝 상태마다. 순환도 활성 위반이다)
    L1  사용자 취소는 결국 원장에 기록된다: want=1 또는 intent=1 이면 run=A (먼저 완료됐으면 D).
    L1e 취소의 효과: intent=1 이면 범위의 프로세스가 0.
    L1p 일시정지는 기록되거나 실패가 보고된다.
    L2  살아 있는 run은 결국 진행한다.
변이(mutant): 장치를 하나씩 끄고 같은 검사를 돌린다. 반례가 나와야 모델이 그 장치를 실제로 본다.
모델 2: 보류. 모델 3: 시작과 취소의 경합(요청 R, 재시도, 다시 시작 R′, genesis 전 starter 사망). 모델 4: 대기와 기한.

7판에서 넓힌 것(계약 §0, §6.6, §4.6). 감시자는 죽을 뿐 아니라 멈출 수 있다(guard == 2). 멈춘 감시자는
무효이고 범위 밖의 다음 주체가 커널 증거로 끝낸 뒤 새로 뗀다(guard_progress). F2 의 후속 호출은 범위 밖의 것이다.
워커 잎 안의 af 가 감시자를 떼는 변이(guard == 3, inleaf_no_guard)를 더했다. 모델 3 에 죽은 starter 의 후손과
시작 범위(start_scope), 묘비를 본 starter 가 스스로 되돌리지 않는 것을 넣었다.

설계 변경 #62(안내 §8). 모델 3 에 시작 범위의 격리(S6)와 변이 start_scope_unique 를 넣었다. 시작 범위의 이름이
요청마다 다르지 않으면(요청 id 를 잘라 쓰면) 한 요청의 끝내기·가입 전 정리·busy 판정이 다른 요청의 구성원에 닿는다.

설계 변경 #135(안내 §8). 모델 12(원격 표면)를 더했다. 모델 1–4 의 전이는 그대로다. F2 의 후속 호출 출처에
헤드리스 호스트의 상시 타이머를 더했다(모델 12 의 remote_no_vm_timer 가 모델 1 의 "후속 호출 없음"과 같다).
"""
import sys
from collections import deque

L, P, A, D = 0, 1, 2, 3
F = ["run", "att", "intent", "want", "ck", "pc", "guard", "worker", "sup", "hosted",
     "gate", "stray", "frozen", "lock", "res", "host", "launch", "oc", "adm", "dc", "rk"]
IX = {n: i for i, n in enumerate(F)}
INIT = (L, 1, 0, 0, 0, 0, 0, 1, 1, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0)
MAXATT = 3

BASE = dict(spawn_gate=True, attempt_check=True, single_check=True, cgroup=True, intent=True,
            owner_evidence=True, guard=True, followup=True, sweep_handover=True, control_leaf=True,
            busy_not_failure=True,
            refusal_not_failure=True, thaw=True, freeze=True, frozen_wait=True, live_orphan=True,
            die_with_host=True, holder_deadline=True, gate_recheck=True, pdeathsig=True,
            gate_intent_check=True, commit_gate=True, recheck_under_lock=True, sup_watch=True,
            guard_waits=True, kill_only_leaf=True, immortal=False,
            guard_progress=True, inleaf_no_guard=True, env_guard_stop=True)


def upd(s, **kw):
    t = list(s)
    for k, v in kw.items():
        t[IX[k]] = v
    return tuple(t)


def members(s):
    # worker + gate + stray + adm + (잎 안에서 부른 취소 명령)
    # 7판: 워커 잎 안의 af 가 뗀 감시자(guard == 3, 변이에서만)도 그 잎의 구성원이다
    return s[7] + s[10] + s[11] + s[18] + (1 if (s[4] == 3 and s[5]) else 0) + (1 if s[6] == 3 else 0)


def killed(s, leaf_only=False):
    """범위(또는 워커 잎)의 cgroup.kill 결과. 잎 안에서 부른 취소 명령도 구성원이라 죽는다."""
    run, att, intent, want, ck, pc, guard, worker, sup, hosted, gate, stray, frozen, lock, res, host, launch, oc, adm, dc, rk = s
    kw = dict(worker=0, stray=0, sup=0, hosted=0, adm=0)
    if not leaf_only:
        kw["gate"] = 0
        if frozen >= 1:
            kw["frozen"] = 2
    if lock in (2, 4):
        kw["lock"] = 0  # 워커가 부른 af 는 구성원이라 죽는다. 게이트는 자식이 죽은 것을 보고 놓는다
    if ck == 3 and pc:
        kw.update(pc=0, ck=0)
    if guard == 3:
        kw["guard"] = 0  # 잎 안에서 뗀 감시자는 구성원이라 함께 죽는다
    kw["dc"] = 0
    return kw


def trans(s, c):
    """(label, kind, target) 목록. target 이 문자열이면 안전 위반."""
    run, att, intent, want, ck, pc, guard, worker, sup, hosted, gate, stray, frozen, lock, res, host, launch, oc, adm, dc, rk = s
    mem = worker + gate + stray + adm + (1 if (ck == 3 and pc) else 0) + (oc if c["control_leaf"] else 0) + (1 if guard == 3 else 0)
    o = []
    E = lambda lab, t: o.append((lab, "env", t))
    Pg = lambda lab, t: o.append((lab, "prog", t))
    U = lambda **kw: upd(s, **kw)
    can_run = frozen != 2
    stopped = run in (P, A)
    pend = intent == 1 and run in (L, P)        # intent_pending
    stop = stopped or intent == 1
    keep_sup = c["sup_watch"] and sup == 1 and intent == 1   # 표지가 있으면 감독자는 조정을 끝낼 때까지 남는다

    def kill(leaf_only=False):
        kw = killed(s, leaf_only=leaf_only)
        if keep_sup:
            kw["sup"] = 1
        if not leaf_only and c["control_leaf"]:
            kw["oc"] = 0  # 범위 밖에서 일하던 af 는 control 잎의 구성원이라 함께 끝난다
        return kw

    # ---- 사용자 -------------------------------------------------------------
    if pc == 0 and run != A:
        E("user:취소(범위 밖에서 af abort)", U(ck=1, pc=1, want=(1 if run != D else want)))
        if worker and can_run:
            E("worker:워커가 잎 안에서 af abort 를 부름", U(ck=3, pc=1, want=(1 if run != D else want)))
    if pc == 0 and run == L and intent == 0 and want == 0:
        E("user:일시정지(범위 밖에서 af pause)", U(ck=2, pc=1, want=2))
    if run == P and pc == 0 and lock == 0 and intent == 0 and att < MAXATT and mem == 0 and frozen == 0:
        E("user:재개(run.resumed + attempt.reserved{cause:resume})", U(run=L, att=att + 1))

    # ---- 호스트 ---------------------------------------------------------------
    if host == 1 and launch == 0:
        E("host:실행 요청을 냄(메시지→resume, 복구, 자동 재시도, 붙이기. 원장을 안 봐도 됨)", U(launch=att))
    if host == 1 and launch != 0 and adm == 0:
        def join(dup):
            # 게이트 1단계: lock 아래 검사를 지나 잎을 만들고 자식이 가입한다(아직 exec 전)
            if c["spawn_gate"]:
                if dup:
                    E("gate:검사 통과, 자식이 잎에 가입(승인 전) [실행 요청 중복 남음]", U(adm=1, sup=1, lock=4))
                else:
                    Pg("gate:검사 통과, 자식이 잎에 가입(승인 전)", U(adm=1, sup=1, lock=4, launch=0))
            else:
                if stopped or run == D:
                    E("gate 없음:실행", "I1 정지가 적힌 뒤 워커가 실행 범위에 들어옴")
                elif launch != att:
                    E("gate 없음:실행", "I2 낡은 attempt 의 실행 요청이 워커가 됨")
                elif worker:
                    E("gate 없음:실행", "I5 워커 둘")
                else:
                    Pg("gate 없음:워커 실행", U(worker=1, sup=1, hosted=1, launch=0))
        if not c["spawn_gate"]:
            join(False)
        elif lock != 0:
            if not c["busy_not_failure"]:
                E("gate:run lock 5초 초과(busy)", "I4 게이트 거부(busy)가 실패 기록을 만듦")
            else:
                E("gate:busy → 건너뜀. 호스트가 이 실행 요청을 버림", U(launch=0))
        else:
            why = None
            if run != L:
                why = "run_not_live"
            elif c["gate_intent_check"] and intent == 1:
                why = "run_not_live(표지)"
            elif c["attempt_check"] and launch != att:
                why = "stale_attempt"
            elif c["single_check"] and (worker or stray):
                why = "already_running"
            if why is None:
                if launch != att:
                    E("gate:실행", "I2 낡은 attempt 의 실행 요청이 워커가 됨")
                elif worker:
                    E("gate:실행", "I5 워커 둘")
                else:
                    join(False)
                    join(True)
            elif not c["refusal_not_failure"]:
                E("gate:거부(%s)" % why, "I4 게이트 거부(%s)가 실패 기록을 만듦" % why)
            else:
                Pg("gate:거부(%s) → 건너뜀" % why, U(launch=0))
    if adm == 1 and lock == 4 and sup == 1:
        # 게이트 2단계: 가입을 cgroup.procs 로 확인 → lock 아래 표지·원장 재확인 → 영수증·상태 줄 → 승인 바이트
        if stopped or run == D:
            Pg("gate:재확인에서 run 이 살아 있지 않음 → 자식을 끝내고 거부",
               U(adm=0, sup=(1 if (c["sup_watch"] and intent == 1) else 0), lock=0))
        elif intent == 1 and c["gate_intent_check"]:
            Pg("gate:재확인에서 표지를 봄 → 자식을 끝내고 거부. 이 감독자가 조정을 이어받는다",
               U(adm=0, sup=(1 if c["sup_watch"] else 0), lock=0))
        elif intent == 1:
            E("gate:승인", "I3 게이트가 표지를 보고도 exec 를 승인함")
        else:
            Pg("gate:승인 바이트 → 워커 exec, lock 해제", U(adm=0, worker=1, hosted=1, lock=0))
    if host == 1:
        kw = dict(host=0, hosted=0)
        if c["die_with_host"] and sup == 1:
            kw.update(kill(leaf_only=True))
        E("crash:host(감독자는 부모가 죽으면 자기 잎을 끝내고 끝난다)", U(**kw))
    else:
        E("restart:host", U(host=1))

    # ---- 워커와 그 자식 -------------------------------------------------------
    if worker and can_run:
        if lock == 0:
            E("worker:af continue 가 run lock 잡음", U(lock=2))
        if lock == 2:
            E("worker:af continue 가 run lock 놓음", U(lock=0))
            if run == L and att < MAXATT:
                E("worker:af 가 스스로 attempt 를 회전(take-over·retry)", U(att=att + 1))
            if run == L:
                # run.done 커밋. 덧붙이기는 commit gate 아래에서 [표지 확인 → rename] 을 한다
                if c["commit_gate"]:
                    if intent == 0:
                        E("worker:af 가 run.done 을 커밋", U(run=D, lock=0))
                    else:
                        E("worker:af 가 쓰기 직전에 표지를 봄 → 쓰지 않고 끝남(잎 안의 af 는 승격하지 않는다)", U(lock=0))
                elif dc == 0 and intent == 0:
                    E("worker:af 가 표지 없음을 확인(rename 전)", U(dc=1))
                elif dc == 1:
                    if intent == 1:
                        E("worker:af 가 run.done 을 rename", "I10 표지가 공개된 뒤 run.done 이 커밋됨")
                    else:
                        E("worker:af 가 run.done 을 커밋", U(run=D, lock=0, dc=0))
        if stray == 0:
            if stopped:
                E("worker:setsid 자식 fork", "I1b 정지가 적힌 뒤 프로세스가 fork 함")
            else:
                E("worker:setsid 로 벗어난 자식 fork(잎에는 남음)", U(stray=1))
        E("worker:index.lock 생성/해제", U(res=1 - res))
    if gate and can_run:
        E("verify 게이트:끝남", U(gate=0))
    if worker:
        E("crash:worker", U(worker=0, hosted=0, dc=0, lock=(0 if lock == 2 else lock)))
    if sup and not c["immortal"]:
        kw = dict(sup=0, adm=0)
        if lock == 4:
            kw["lock"] = 0
        if c["pdeathsig"]:
            kw.update(worker=0, hosted=0, dc=0)
            if lock == 2:
                kw["lock"] = 0
        E("crash:감독자(SIGKILL)" + (" → PDEATHSIG 로 직접 자식 종료" if c["pdeathsig"] else ", 워커는 남음"), U(**kw))
    # 범위 밖에서 돈 af continue: job 을 lock 아래에서 적고, provision 은 lock 밖에서 한 뒤 verify 잎에 게이트를 넣는다
    if run == L and oc == 0 and lock == 0:
        E("outside:af continue 가 job 을 적고 provision 시작", U(oc=1))
    oc_runs = oc == 1 and (can_run or not c["control_leaf"])
    if oc == 1:
        E("crash:범위 밖 af continue", U(oc=0))
    if oc_runs and res == 0:
        E("outside:verify 디렉터리·캐시를 만듦", U(res=1))
    if oc_runs:
        if c["gate_recheck"]:
            if lock == 0:
                if run == L and intent == 0 and gate == 0:
                    E("outside:lock 을 다시 잡고 재검사 통과 → verify 잎에 넣음", U(gate=1, oc=0))
                else:
                    E("outside:재검사에서 거부 → 끝냄", U(oc=0))
        elif stopped:
            E("outside:provision 끝, 게이트 실행", "I1 정지가 적힌 뒤 verify 게이트가 실행 범위에 들어옴")
        elif gate == 0 and run == L:
            E("outside:provision 끝, 재검사 없이 verify 잎에 넣음", U(gate=1, oc=0))
    if lock == 0:
        E("outside:범위 밖의 af 가 run lock 잡음(멈출 수 있다)", U(lock=3))
    if lock == 3:
        E("outside:범위 밖의 af 가 run lock 놓음", U(lock=0))

    # ---- 낡은 조정(읽은 뒤 멈췄다가 나중에 움직인다) -----------------------------------
    if rk == 0:
        if run == P and mem > 0:
            E("조정 A:paused 를 읽고 범위 종료를 하려다 멈춤", U(rk=1))
        if run == L and sup == 0 and (worker or stray):
            E("조정 A:고아 잎을 보고 끝내려다 멈춤", U(rk=2))
    else:
        if c["recheck_under_lock"]:
            if lock == 0:
                ok = (rk == 1 and run == P) or (rk == 2 and run == L and sup == 0)
                if ok and (worker or stray or gate or adm):
                    E("조정 A:lock 아래에서 다시 읽고 실행", U(**dict(kill(leaf_only=(rk == 2)), rk=0)))
                else:
                    E("조정 A:lock 아래에서 다시 읽으니 달라짐 → 그만둠", U(rk=0))
        else:
            if run == L and worker and sup == 1:
                E("조정 A:다시 읽지 않고 종료 실행", "I7 낡은 조정이 살아 있는 run 의 워커를 끝냄")
            else:
                E("조정 A:다시 읽지 않고 종료 실행", U(**dict(kill(leaf_only=(rk == 2)), rk=0)))

    # ---- 고장: 중단 명령, 감시자 ------------------------------------------------
    if pc != 0:
        E("crash:중단 명령(pc=%d)" % pc,
          U(pc=0, ck=0, lock=(0 if lock == 1 else lock), want=(0 if ck == 2 else want)))
    if guard and not c["immortal"]:
        E("crash:감시자", U(guard=0))
    # 7판: 감시자가 멈춘다(SIGSTOP). pid 는 살아 있지만 나아가지 않는다. guard == 2
    if guard == 1 and not c["immortal"] and c["env_guard_stop"]:
        E("stop:감시자가 멈춤(SIGSTOP). 살아 있지만 나아가지 않는다", U(guard=2))
    # 7판 변이: 워커 잎 안의 af 호출이 sweep 을 하고 감시자를 뗀다. 잎 안이라 cgroup 에 쓰지 못한다. guard == 3
    if (not c["inleaf_no_guard"]) and guard == 0 and worker == 1 and can_run and needs_cleanup(s):
        E("변이:워커 잎 안의 af 호출이 감시자를 뗌(잎 안이라 아무것도 끝내지 못한다)", U(guard=3))

    # ---- 커널, 감독자 (prog) ---------------------------------------------------
    if frozen == 1:
        Pg("kernel:동결 완료(cgroup.events frozen 1)", U(frozen=2))
    sup_busy = c["sup_watch"] and intent == 1 and not (run in (A, D) and mem == 0 and res == 0 and frozen == 0)
    if sup == 1 and worker == 0 and adm == 0 and not sup_busy:
        Pg("감독자:자식이 끝남 → 자기 잎 cgroup.kill 후 종료", U(**dict(kill(leaf_only=True))))
    if sup == 1 and c["sup_watch"] and intent == 1 and (worker or stray or adm):
        kw = kill(leaf_only=True)
        if not c["kill_only_leaf"]:
            kw["guard"] = 0  # 변이: 프로세스 그룹·입양 자식 정리가 잎 밖의 제어 프로세스(감시자)에도 닿는다
            if ck in (1, 2) and pc:
                kw.update(pc=0, ck=0)
                if lock == 1:
                    kw["lock"] = 0
        Pg("감독자:표지를 봄 → 자기 잎 cgroup.kill(조정을 이어받는다)", U(**kw))

    # ---- 중단 명령의 다음 단계 (prog) ---------------------------------------------
    if pc != 0:
        fz = (1 if mem > 0 else 2)
        if ck == 3:  # 잎 안에서 부른 취소: 표지만 공개하고 끝난다(종료 코드 4). cgroup 파일에 쓰지 않는다
            if can_run:
                Pg("abort(잎 안):표지를 공개하고 끝남. 감독자가 이어받는다", U(intent=(1 if c["intent"] else intent), pc=0, ck=0))
        elif pc == 1:
            Pg("stop:감시자를 뗌", U(guard=(1 if c["guard"] else guard), pc=2))
        elif ck == 1:  # ---- 취소: 표지 → 동결 → 종료 → lock → 기록
            if pc == 2:
                Pg("abort:commit gate 아래에서 표지 공개", U(intent=(1 if c["intent"] else intent), pc=3))
            elif pc == 3:
                Pg("abort:범위 동결을 씀", U(frozen=(fz if (c["freeze"] and frozen == 0) else frozen), pc=4))
            elif pc == 4:
                if c["cgroup"]:
                    kw = kill()
                    kw["pc"] = 5
                    Pg("abort:범위 cgroup.kill(lock 없이)", U(**kw))
                else:
                    Pg("abort:(cgroup 없음) 워커 프로세스 그룹만 종료",
                       U(worker=0, sup=0, hosted=0, adm=0, lock=(0 if lock in (2, 4) else lock), pc=5))
            elif pc == 5:
                if lock == 0:
                    Pg("abort:run lock 획득", U(lock=1, pc=6))
                elif c["owner_evidence"]:
                    kw = dict(lock=1, pc=6)
                    if lock == 4:
                        kw.update(adm=0, sup=0)
                    Pg("abort:lock 보유자를 커널 증거로 확인해 끝내고 획득", U(**kw))
                else:
                    Pg("abort:lock 을 못 잡고 끝남(%s)" % ("종료 코드 4, 표지는 남음" if intent else "종료 코드 3, 기록 없음"),
                       U(pc=0, ck=0))
            elif pc == 6:
                if run in (A, D):
                    Pg("abort:이미 끝 레코드가 있음 → lock 해제", U(lock=0, want=0, pc=7))
                elif c["freeze"] and frozen == 0:
                    Pg("abort:lock 아래에서 동결을 다시 씀", U(frozen=fz))
                elif (not c["frozen_wait"]) or frozen != 1:
                    Pg("abort:run.aborted 기록, lock 해제", U(run=A, lock=0, want=0, pc=7))
        elif ck == 2:  # ---- 일시정지: lock → 동결(대기) → 기록
            if pc == 2:
                if lock == 0 or c["owner_evidence"]:
                    if run == L and intent == 0:
                        kw = dict(lock=1, pc=3)
                        if lock == 4:
                            kw.update(adm=0, sup=0)
                        Pg("pause:run lock 획득" + ("" if lock == 0 else "(보유자를 커널 증거로 끝냄)"), U(**kw))
                    else:
                        Pg("pause:살아 있는 run 이 아님 → 종료 코드 2(보고)", U(pc=0, ck=0, want=0))
                else:
                    Pg("pause:lock 을 못 잡음 → 종료 코드 3(보고). 바뀐 것 없음", U(pc=0, ck=0, want=0))
            elif pc == 3:
                Pg("pause:범위 동결을 씀", U(frozen=(fz if (c["freeze"] and frozen == 0) else frozen), pc=4))
            elif pc == 4:
                if (not c["frozen_wait"]) or frozen != 1:
                    Pg("pause:run.paused 기록, lock 해제", U(run=P, lock=0, want=0, pc=7))
        if pc == 7:
            Pg("stop:끝남", U(pc=0, ck=0))

    # ---- 조정(prog). 부르는 주체가 있어야 돈다 ------------------------------------
    rc = pc == 7 or guard == 1 or (c["sup_watch"] and sup == 1 and intent == 1)
    rcl = c["followup"] and not c["sweep_handover"]   # 변이: 후속 호출이 2초짜리 sweep 만 하고 인계하지 않는다
    if rc or rcl:
        if stop and mem > 0 and not (run == D and intent == 0):
            if c["cgroup"]:
                Pg("reconcile:범위 cgroup.kill → 구성원 0", U(**kill()))
            elif worker:
                Pg("reconcile:(cgroup 없음) 워커 프로세스 그룹만 종료",
                   U(worker=0, sup=0, hosted=0, lock=(0 if lock == 2 else lock)))
        if pend:
            fz_ok = (not c["freeze"]) or frozen == 2 or (frozen == 1 and not c["frozen_wait"])
            if c["freeze"] and frozen == 0:
                Pg("reconcile:승격 전에 범위 동결을 씀", U(frozen=(1 if mem > 0 else 2)))
            elif lock == 0 and fz_ok:
                Pg("reconcile:lock 아래에서 동결을 확인하고 표지를 원장으로 승격(run.aborted)", U(run=A, want=0))
            elif lock == 3 and c["owner_evidence"] and rc:
                Pg("reconcile:5초를 기다린 뒤 멈춘 lock 보유자를 커널 증거로 끝냄", U(lock=0))
        if run != L and mem == 0 and res:
            Pg("reconcile:범위가 빈 것을 확인하고 잔여물 제거", U(res=0))
        if (run in (A, D) or (run == P and intent == 0)) and mem == 0 and frozen >= 1:
            Pg("reconcile:빈 잎 제거(동결 해제)", U(frozen=0))
        if c["thaw"] and run in (L, D) and intent == 0 and frozen >= 1:
            if lock == 0:
                Pg("reconcile:기록 없는 동결을 lock 아래에서 해제", U(frozen=0))
            elif lock in (2, 3) and c["owner_evidence"] and rc:
                Pg("reconcile:동결된(또는 멈춘) lock 보유자를 끝내고 동결 해제", U(lock=0, frozen=0))
    if c["live_orphan"] and run == L and sup == 0 and (worker or stray) and (c["followup"] or host == 1):
        Pg("gate/reconcile:lock 아래에서 감독자가 죽은 워커 잎을 끝냄", U(**kill(leaf_only=True)))
    if c["holder_deadline"] and lock == 3 and run == L and intent == 0:
        Pg("대기자:60초 넘게 lock 을 쥔 af 를 커널 증거로 끝냄", U(lock=0))
    if guard == 1 and (pc == 0 or ck == 3 or not c["guard_waits"]):
        idle = run in (L, D) and intent == 0 and frozen == 0
        done = run != L and mem == 0 and res == 0 and frozen == 0 and not pend
        if idle or done:
            Pg("감시자:할 일 없음 → 끝남", U(guard=0))

    # ---- 재시도(prog, 가장 낮은 순위) --------------------------------------------
    if not any(k == "prog" and not isinstance(t, str) and t != s for _, k, t in o):
        if want == 1 and pc == 0 and intent == 0 and run not in (A, D):
            Pg("F3:취소를 낸 쪽이 다시 냄", U(ck=1, pc=1))
        if host == 1 and run == L and intent == 0 and worker == 0 and launch == 0 and adm == 0:
            Pg("F4:호스트가 워커 붙이기를 다시 시도", U(launch=att))
        if c["followup"] and c["sweep_handover"] and guard == 0 and (pc == 0 or ck == 3) and needs_cleanup(s):
            Pg("F2:잎 밖의 후속 af 호출(또는 타이머) → 스스로 못 끝내면 감시자를 떼어 인계", U(guard=1))
        # 7판: 감시자의 유효성. 멈췄거나(2) 범위 안에 있는(3) 감시자는 무효다. 커널 증거로 끝내고 다시 뗀다
        if c["followup"] and c["guard_progress"] and guard in (2, 3):
            Pg("F2:잎 밖의 후속 af 호출이 무효한 감시자(멈춤, 범위 안)를 커널 증거로 끝냄", U(guard=0))
    return o


def needs_cleanup(s):
    """af status 가 '정리 대기' 로 보여 주는 상태인가."""
    run, att, intent, want, ck, pc, guard, worker, sup, hosted, gate, stray, frozen, lock, res, host, launch, oc, adm, dc, rk = s
    mem = members(s) + oc
    if intent == 1 and (run in (L, P) or mem or res or frozen):
        return True
    if run in (P, A) and (mem or res or frozen):
        return True
    if run in (L, D) and intent == 0 and frozen:
        return True
    return False


def sink_checks(s):
    """끝 상태에서 깨진 성질의 이름 목록."""
    run, att, intent, want, ck, pc, guard, worker, sup, hosted, gate, stray, frozen, lock, res, host, launch, oc, adm, dc, rk = s
    mem = members(s)
    bad = []
    half = pc != 0 or guard != 0 or lock in (1, 4) or adm != 0
    if run == L:
        half = half or frozen != 0
    elif run == D and intent == 0:
        half = half or frozen != 0
    else:
        half = half or mem != 0 or res != 0 or frozen != 0
    if half:
        bad.append("C")
    if (want == 1 or intent == 1) and run not in (A, D):
        bad.append("L1")
    if intent == 1 and (mem != 0 or oc):
        bad.append("L1e")
    if run in (P, A) and oc and "C" not in bad:
        bad.append("C")
    if want == 2 and run != P:
        bad.append("L1p")
    if run == L and intent == 0 and host == 1 and want == 0:
        if not (worker == 1 and hosted == 1 and frozen == 0 and lock not in (1, 3, 4)):
            bad.append("L2")
    return bad


def cycle_class(s):
    run, intent, want = s[0], s[2], s[3]
    if (want == 1 or intent == 1) and run not in (A, D):
        return "L1"
    if want == 2:
        return "L1p"
    if run == L:
        return "L2"
    return "C"


def explore(tr, init, cfg, sinks, cyc_class=None, terminal=None):
    parent = {init: None}
    q = deque([init])
    nt = 0
    prog = {}
    viol = {}
    while q:
        s = q.popleft()
        pl = []
        for lab, kind, t in tr(s, cfg):
            nt += 1
            if isinstance(t, str):
                viol.setdefault(t.split(" ")[0], (t, s, lab))
                continue
            if terminal is not None and terminal(s) and not terminal(t):
                viol.setdefault("I6", ("I6 끝 상태에서 나가는 전이", s, lab))
            if kind == "prog" and t != s:
                pl.append(t)
            if t not in parent:
                parent[t] = (s, lab)
                q.append(t)
        prog[s] = pl
    bad = {}
    for s, pl in prog.items():
        if not pl:
            for name in sinks(s):
                if name not in bad:
                    bad[name] = [0, s]
                bad[name][0] += 1
    cyc = None
    color = {}
    for root in prog:
        if root in color:
            continue
        stack = [(root, iter(prog[root]))]
        color[root] = 1
        while stack and cyc is None:
            node, it = stack[-1]
            for nx in it:
                cc = color.get(nx)
                if cc is None:
                    color[nx] = 1
                    stack.append((nx, iter(prog[nx])))
                    break
                if cc == 1:
                    cyc = nx
                    break
            else:
                color[node] = 2
                stack.pop()
        if cyc is not None:
            break
    return dict(states=len(parent), transitions=nt, viol=viol, bad=bad, cycle=cyc, parent=parent,
                cyc_class=(cyc_class(cyc) if (cyc is not None and cyc_class) else ("C" if cyc is not None else None)))


def trace(parent, s):
    steps = []
    while parent[s] is not None:
        p, lab = parent[s]
        steps.append(lab)
        s = p
    return list(reversed(steps))


def show(s, names):
    return " ".join("%s=%s" % (n, v) for n, v in zip(names, s))


def found(res):
    names = sorted(set(res["viol"]) | set(res["bad"]))
    if res["cycle"] is not None:
        names.append("순환(%s)" % res["cyc_class"])
    return names


def report(name, res, names, expect_clean, props=None, detail=True):
    got = found(res)
    ok = not got
    print("%-44s 상태 %8d  전이 %9d  %s" % (name, res["states"], res["transitions"],
                                          "반례 0" if ok else "반례: " + ", ".join(got)))
    if props:
        cnt = []
        for p in props:
            n = (1 if p in res["viol"] else 0) + (res["bad"][p][0] if p in res["bad"] else 0)
            if res["cycle"] is not None and res["cyc_class"] == p:
                n += 1
            cnt.append("%s=%d" % (p, n))
        print("    성질별 반례 수: " + " ".join(cnt) + "  순환=%d" % (0 if res["cycle"] is None else 1))
    if not ok and detail:
        if res["viol"]:
            what, s, lab = res["viol"][sorted(res["viol"])[0]]
            print("    위반: %s" % what)
            for i, st in enumerate(trace(res["parent"], s) + [lab], 1):
                print("      %2d. %s" % (i, st))
        elif res["bad"]:
            k = sorted(res["bad"])[0]
            s = res["bad"][k][1]
            print("    %s 위반: 진행 전이만으로는 더 나아가지 못하는 끝 상태" % k)
            for i, st in enumerate(trace(res["parent"], s), 1):
                print("      %2d. %s" % (i, st))
            print("      끝 상태: %s" % show(s, names))
        else:
            print("    %s 위반: 진행 전이에 순환이 있다(목표에 닿지 못하고 돈다): %s" % (res["cyc_class"], show(res["cycle"], names)))
    if ok != expect_clean:
        print("    !! 기대와 다름 (기대: %s)" % ("반례 0" if expect_clean else "반례 있음"))
    return ok == expect_clean


# ---------------------------------------------------------------------------
# 모델 2: 프로젝트/전체 보류(hold). run 둘, PM 세션, 시작 요청 경합. (d 는 호스트)
# ---------------------------------------------------------------------------
F2 = ["hold", "r1", "w1", "r2", "w2", "pm", "req", "d", "hp"]
IX2 = {n: i for i, n in enumerate(F2)}
N = 3  # run 없음
INIT2 = (0, L, 1, N, 0, 1, 0, 1, 0)
BASE2 = dict(start_gate=True, spawn_gate=True, reconcile_anyone=True)


def upd2(s, **kw):
    t = list(s)
    for k, v in kw.items():
        t[IX2[k]] = v
    return tuple(t)


def trans2(s, c):
    g = lambda n: s[IX2[n]]
    hold, r1, w1, r2, w2, pm, req, d, hp = (g(n) for n in F2)
    o = []
    E = lambda lab, t: o.append((lab, "env", t))
    Pg = lambda lab, t: o.append((lab, "prog", t))
    # hold: 0 없음, 1 일시정지 보류, 2 취소 보류. hp: 보류를 건 프로세스의 단계(0 없음, 1 기록 전)
    if hold == 0 and hp == 0:
        E("user:프로젝트 일시정지(af hold --pause 시작)", upd2(s, hp=1))
        E("user:프로젝트 취소(af hold --cancel 시작)", upd2(s, hp=2))
    if hp in (1, 2):
        Pg("hold:제어 원장에 보류 기록", upd2(s, hold=hp, hp=0))
        E("crash:보류 프로세스(기록 전)", upd2(s, hp=0))
    if hold != 0:
        E("user:재개(보류 해제)", upd2(s, hold=0))
    # PM: 데몬 검사를 통과한 시작 요청이 나중에 실행된다(경합).
    if d == 1 and pm == 1 and req == 0 and hold == 0 and r2 == N:
        E("PM:워커 시작 요청(데몬 검사 통과)", upd2(s, req=1))
    if req == 1:
        if c["start_gate"] and hold != 0:
            E("af start 거부(보류 중)", upd2(s, req=0))
        elif hold != 0:
            E("af start", "H1 보류 뒤에 새 run 이 생김")
        else:
            E("af start → run 2 생성, 워커 실행", upd2(s, req=0, r2=L, w2=1))
    # 워커 재실행 시도(복구·메시지)
    for rn, wn in (("r1", "w1"), ("r2", "w2")):
        rv, wv = g(rn), g(wn)
        if rv == L and wv == 0 and d == 1:
            if hold != 0 and not c["spawn_gate"]:
                E("워커 재실행(%s)" % rn, "H2 보류 중에 워커가 실행됨")
            elif hold == 0:
                E("워커 재실행(%s, 게이트 통과)" % rn, upd2(s, **{wn: 1}))
        if wv == 1:
            E("crash:worker(%s)" % rn, upd2(s, **{wn: 0}))
    if pm == 0 and hold == 0 and d == 1:
        E("PM 세션 다시 띄움", upd2(s, pm=1))
    E("crash:daemon" if d else "restart:daemon", upd2(s, d=1 - d))
    # 조정
    if c["reconcile_anyone"] or d == 1:
        if hold != 0 and pm == 1:
            Pg("reconcile:PM 세션 범위 종료", upd2(s, pm=0))
        for rn, wn in (("r1", "w1"), ("r2", "w2")):
            rv, wv = g(rn), g(wn)
            if hold == 2 and rv in (L, P):
                Pg("reconcile:%s 에 run.aborted 기록" % rn, upd2(s, **{rn: A}))
            if wv == 1 and (hold != 0 or rv == A):
                Pg("reconcile:%s 범위 cgroup.kill" % rn, upd2(s, **{wn: 0}))
    return o


def converged2(s):
    g = lambda n: s[IX2[n]]
    if g("hp") != 0:
        return False
    if g("hold") == 0:
        return not (g("r1") == A and g("w1")) and not (g("r2") == A and g("w2"))
    if g("pm") or g("w1") or g("w2"):
        return False
    if g("hold") == 2 and (g("r1") in (L, P) or g("r2") in (L, P)):
        return False
    return True




# ---------------------------------------------------------------------------
# 모델 3: 시작과 취소의 경합. 카드(origin) 하나에 시작 요청 R 과, 다시 시작 R′.
#   제어 원장의 짧은 lock 아래에서 원자적으로 하는 일:
#     starter 1단계: 묘비 확인 → start.requested{q, run id} 기록(그 뒤에야 호스트가 "시작됨"을 돌려준다)
#     (lock 밖) worktree 와 시작 journal 을 만든다. journal 은 start.requested 에 적힌 run id 로 찾을 수 있다
#     starter 2단계: 묘비 확인 → 같은 q 의 run 이 있으면 그것을 돌려줌 → 없으면 genesis
#     canceller    : 그 origin 의 가장 최근 start.requested 를 찾아, run 이 있으면 abort, 없으면 묘비.
#                    묘비를 쓴 요청의 journal 이 남았고 그 starter 가 죽었으면 journal 을 되돌린다
#   rq: 0 없음, 1 requested, 2 run 진행 중, 3 run aborted, 4 묘비.  j: 그 요청의 worktree·journal 이 genesis 없이 있다.
#   sa, sb: 요청 R 의 starter 와 그 재시도(같은 요청 id). sc: R′ 의 starter. 단계 0 없음, 1 요청 전, 2 요청 뒤.
#   cp: canceller. ct: 변이에서 미리 정한 대상. cx: 그 취소가 R′ 이 요청된 뒤에 나왔다. cd: 그 취소가 끝났다.
# ---------------------------------------------------------------------------
#   7판: g1, g2 = 죽은 starter 가 남긴 후손(git worktree add 와 그 훅)이 살아 있다. 시작 범위(start_scope)가 없으면
#   되돌리기 뒤에 그 후손이 워크트리를 다시 만들 수 있다(S5).
#   설계 변경 #62(안내 §8): 시작 범위의 이름은 요청 id 전체라서 요청마다 다르다(start_scope_unique). 이름을 잘라 R 과 R′ 이
#   같은 cgroup 을 쓰면(변이) 한 요청의 끝내기·가입 전 정리·busy 판정이 다른 요청의 구성원에 닿는다(S6).
F3 = ["r1", "r2", "sa", "sb", "sc", "cp", "ct", "cx", "cd", "retry", "j1", "j2", "g1", "g2"]
INIT3 = (0, 0, 1, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0)
BASE3 = dict(idempotent=True, tomb_check=True, by_origin=True, requested_first=True, journal_link=True, sweep_sees_requests=True,
             start_scope=True, start_scope_unique=True)
MEM3 = (dict(sa=0, sb=0, g1=0), dict(sc=0, g2=0))  # 요청 R, R′ 의 시작 범위에서 cgroup.kill 이 끝내는 구성원


def trans3(s, c):
    r1, r2, sa, sb, sc, cp, ct, cx, cd, retry, j1, j2, g1, g2 = s
    o = []
    E = lambda lab, t: o.append((lab, "env", t))
    Pg = lambda lab, t: o.append((lab, "prog", t))

    def U(**kw):
        d = dict(zip(F3, s))
        d.update(kw)
        return tuple(d[n] for n in F3)

    # 변이(start_scope_unique 끔): R 과 R′ 의 시작 범위가 같은 cgroup 이다. 구성원은 범위에 든 starter(단계 2)와 후손이다
    shared = c["start_scope"] and not c["start_scope_unique"]
    rq_of = (r1, r2)
    joined = (sa == 2 or sb == 2, sc == 2)
    inscope = (joined[0] or g1, joined[1] or g2)

    def end_scope(tgt, **more):
        """요청 tgt(1 = R, 2 = R′)의 시작 범위에 cgroup.kill 을 쓴 뒤의 상태. 문자열이면 안전 위반이다."""
        me, oth = tgt - 1, 2 - tgt
        kw = dict(MEM3[me])
        if shared and inscope[oth]:
            if rq_of[oth] != 4:
                return "S6 시작 범위의 끝내기가 묘비 없는 다른 요청의 starter·후손을 끝냄"
            kw.update(MEM3[oth])  # 그 요청에도 묘비가 있으면 어차피 끝낼 구성원이다
        kw.update(more)
        return U(**kw)

    if retry > 0 and sb == 0 and r1 != 0:
        E("host:응답을 못 받아 같은 요청 R 로 af start 재시도(동시에 돌 수 있다)", U(sb=1, retry=retry - 1))
    if r1 in (3, 4) and r2 == 0 and sc == 0 and j1 == 0:
        E("user:다시 시작(새 요청 R′ 로 af start)", U(sc=1))
    if cp == 0:
        latest_run = 2 if r2 in (2, 3) else 1
        E("user:취소(af abort --origin 시작)", U(cp=1, ct=latest_run, cx=(1 if (r2 != 0 or sc == 2) else 0)))
    for gn, gv, rq, jn, jv in (("g1", g1, r1, "j1", j1), ("g2", g2, r2, "j2", j2)):
        if gv:
            E("후손(%s):아무것도 하지 않고 끝남" % gn, U(**{gn: 0}))
            if rq == 4 and jv == 0:
                E("후손(%s):워크트리를 다시 만듦" % gn, "S5 묘비와 되돌리기가 끝난 뒤에 워크트리가 다시 생김")
            elif rq in (1, 4):
                E("후손(%s):워크트리를 마저 만들고 끝남" % gn, U(**{gn: 0, jn: 1}))
    for nm, ph, q, rq, jn, gn in (("sa", sa, "r1", r1, "j1", "g1"), ("sb", sb, "r1", r1, "j1", "g1"), ("sc", sc, "r2", r2, "j2", "g2")):
        if ph == 0:
            continue
        E("crash:starter(%s). worktree·journal 은 남는다" % nm, U(**{nm: 0}))
        if ph == 2:
            E("crash:starter(%s). 그 후손(git 과 훅)이 살아 남는다" % nm, U(**{nm: 0, gn: 1}))
        if ph == 1:
            if c["tomb_check"] and rq == 4:
                E("starter(%s):묘비 확인 → 거부" % nm, U(**{nm: 0}))
            elif c["idempotent"] and rq in (2, 3):
                E("starter(%s):같은 요청의 run 이 있음 → 그것을 돌려줌" % nm, U(**{nm: 0}))
            elif c["requested_first"]:
                kw = {nm: 2, q: (1 if rq == 0 else rq), jn: (1 if rq in (0, 1) else 0)}
                others = (sa if nm == "sb" else sb) if nm in ("sa", "sb") else 0
                tgt = 2 if nm == "sc" else 1
                if shared and joined[2 - tgt]:
                    E("starter(%s):start.requested 기록 → 시작 범위에 다른 요청의 starter 가 있음" % nm,
                      "S6 다른 요청의 starter 때문에 시작이 busy 로 거부됨")
                else:
                    # 7판: 가입하기 전에, 주인 없는 시작 범위의 구성원(죽은 starter 의 후손)을 끝낸다
                    E("starter(%s):start.requested 기록 → '시작됨'. 이어서 worktree·journal 준비" % nm,
                      end_scope(tgt, **kw) if (c["start_scope"] and not others) else U(**kw))
            else:
                E("starter(%s):(요청을 적지 않고) worktree·journal 준비" % nm, U(**{nm: 2, jn: 1}))
        elif ph == 2:
            if c["tomb_check"] and rq == 4:
                if c["start_scope"]:
                    # 7판: starter 는 스스로 되돌리지 않는다(자기가 그 범위의 구성원이라 "비었다"를 확인할 수 없다)
                    E("starter(%s):최종 확인에서 묘비 → 거부. 되돌리기는 범위 밖의 취소·조정이 한다" % nm, U(**{nm: 0}))
                else:
                    E("starter(%s):최종 확인에서 묘비 → 거부, journal 되돌림" % nm, U(**{nm: 0, jn: 0}))
            elif c["idempotent"] and rq in (2, 3):
                E("starter(%s):최종 확인에서 같은 요청의 run 이 있음 → 그것을 돌려줌" % nm, U(**{nm: 0}))
            elif rq == 4:
                E("starter(%s):genesis" % nm, "S1 취소 묘비 뒤에 run 이 생김")
            elif rq in (2, 3):
                E("starter(%s):genesis" % nm, "S2 같은 요청으로 run 이 둘 생김")
            elif q == "r2" and cd == 1:
                E("starter(%s):genesis" % nm, "S3 다시 시작 뒤에 누른 취소가 끝났는데 그 카드의 run 이 생김")
            else:
                E("starter(%s):genesis(run.created{origin, request_id})" % nm, U(**{nm: 0, q: 2, jn: 0}))
    if cp == 1:
        E("crash:중단 명령", U(cp=0, cx=0))
        tgt = (2 if r2 != 0 else 1) if c["by_origin"] else ct
        q, rq, jn, jv = ("r2", r2, "j2", j2) if tgt == 2 else ("r1", r1, "j1", j1)
        gn = "g2" if tgt == 2 else "g1"
        alive = (sc != 0) if tgt == 2 else (sa != 0 or sb != 0)
        done = dict(cp=0, cd=(1 if cx else cd), cx=0)
        if rq == 2:
            Pg("abort:대상 요청의 run 이 있음 → 취소", U(**dict(done, **{q: 3})))
        elif rq in (0, 1):
            if c["start_scope"]:
                # 7판: 묘비를 먼저 적는다(접수). 그 뒤의 일은 따로다(사이에서 죽을 수 있다)
                Pg("abort:대상 요청에 run 이 없음 → 묘비(start.cancelled)", U(**{q: 4, "cp": 2, "ct": tgt}))
            else:
                kw = dict(done, **{q: 4})
                if jv and not alive and c["journal_link"]:
                    kw[jn] = 0
                Pg("abort:대상 요청에 run 이 없음 → 묘비(start.cancelled). 죽은 starter 의 journal 은 되돌림", U(**kw))
        else:
            Pg("abort:대상이 이미 끝남 → 아무것도 안 함", U(**done))
    if cp == 2:
        E("crash:중단 명령(묘비 뒤)", U(cp=0, cx=0))
        kw = dict(cp=0, cd=(1 if cx else cd), cx=0)
        if c["journal_link"]:
            kw["j2" if ct == 2 else "j1"] = 0
        Pg("abort:그 요청의 시작 범위를 끝내고(starter 와 후손) 빈 것을 본 뒤 journal 을 되돌림", end_scope(2 if ct == 2 else 1, **kw))
    if c["journal_link"] and c["sweep_sees_requests"]:
        if c["start_scope"]:
            # 조정이 보는 것: 묘비가 있는데 journal 이 남았거나 시작 범위가 비지 않았다. 범위가 겹치면(변이) 남의 구성원도 "비지 않았다"다
            if r1 == 4 and (j1 or g1 or (shared and inscope[1])):
                Pg("reconcile:묘비가 있는 요청 R 의 시작 범위를 끝내고 journal 을 되돌림", end_scope(1, j1=0))
            if r2 == 4 and (j2 or g2 or (shared and inscope[0])):
                Pg("reconcile:묘비가 있는 요청 R′ 의 시작 범위를 끝내고 journal 을 되돌림", end_scope(2, j2=0))
        else:
            if r1 == 4 and j1 and sa == 0 and sb == 0:
                Pg("reconcile:묘비가 있는 요청 R 의 주인 없는 journal 을 되돌림", U(j1=0))
            if r2 == 4 and j2 and sc == 0:
                Pg("reconcile:묘비가 있는 요청 R′ 의 주인 없는 journal 을 되돌림", U(j2=0))
    return o


def sinks3(s):
    r1, r2, sa, sb, sc, cp, ct, cx, cd, retry, j1, j2, g1, g2 = s
    bad = []
    if cp != 0:
        bad.append("C")
    if cd == 1 and r2 not in (3, 4):
        bad.append("S3")
    if (r1 == 4 and j1 and sa == 0 and sb == 0) or (r2 == 4 and j2 and sc == 0):
        bad.append("J")
    return bad


# ---------------------------------------------------------------------------
# 모델 4: 대기와 기한. 대기 상태마다 기한이 있고, 넘으면 사람에게 올라간다(INBOX).
#   w: 0 없음, 1 호스트 응답 대기(af 호출 포함), 2 외부 사건 대기(프로바이더 backoff, CI), 3 INBOX 로 올라감.
# ---------------------------------------------------------------------------
F4 = ["run", "w"]
INIT4 = (L, 0)
BASE4 = dict(deadlines=True, close_on_stop=True)


def trans4(s, c):
    run, w = s
    o = []
    E = lambda lab, t: o.append((lab, "env", t))
    Pg = lambda lab, t: o.append((lab, "prog", t))
    if run == L:
        E("user:취소", (A, w))
        if w == 0:
            E("대기 시작(호스트 응답)", (run, 1))
            E("대기 시작(외부 사건)", (run, 2))
    if w in (1, 2):
        E("기다리던 것이 도착", (run, 0))
        if c["deadlines"]:
            Pg("deadline:기한 만료 → INBOX 로 올림", (run, 3))
    if w == 3:
        E("user:INBOX 항목 처리", (run, 0))
        if run != L and c["close_on_stop"]:
            Pg("reconcile:멈춘 run 의 대기 항목을 닫음", (run, 0))
    return o


def sinks4(s):
    run, w = s
    bad = []
    if w in (1, 2):
        bad.append("I9")
    if run != L and w == 3:
        bad.append("C")
    return bad


"""모델 12: 원격 표면. 클라이언트 C(화면) ↔ core 기계 V(원장, af, Desk 서버).

V 안의 중단 절차(계약 §6.4)는 바꾸지 않고 줄여서 쓴다.
  cmd  V 의 중단 명령: 0 없음, 1 도착(표지 전), 2 link() 됨(디렉터리 fsync 전), 3 fsync 를 지남(성공이면 dur=1, 실패면 dur=0)
  vis  표지가 보인다(효력)      dur  표지가 디스크에 내려갔다(접수. 모델 9 의 d)
  run  L 살아 있음, A run.aborted 기록됨, D run.done     mem  범위 안 프로세스
  srv  V 의 Desk 서버(화면의 HTTP 길은 이것이 살아 있어야 한다)      link  C↔V 연결
  wire 0 없음 | 1 요청(대상 고정) | 2 요청(--origin, 변이에서만)
       | 3 응답 0 | 4 응답 4(intent_durability 없음) | 5 응답 4(pending: intent_durability) | 6 응답 1·3 | 7 응답 0 {"already":"done"}
  b    요청 띠: 0 없음, 1 요청 중, 2 접수됨(전원이 나가도 남는다), 6 효력 있음·저장 미확정, 3 접수 여부 미확인, 7 이번 요청 거절됨
  k    카드(core 의 card_state 를 그대로): 0 살아 있음, 1 ABORTING, 5 CANCELLED, 6 완료
  want 사용자가 취소를 원한다      boot 남은 전원 장애 횟수      r2 같은 카드의 다음 run: 0 없음, 1 살아 있음, 2 취소됨

안전  R1 띠가 "접수됨"이면 표지가 있다(전원 장애 뒤에도).   R2 카드가 CANCELLED 면 run.aborted, 완료면 run.done.
      R8 사용자가 누르지 않은 다음 run 은 취소되지 않는다.
수렴  R3 표지가 있으면 V 는 연결과 무관하게 범위 0 + 끝 상태 + 표지 내구화로 간다.
      R4 "요청 중"에 머물지 않는다.   R5 화면이 닿는 끝 상태에서 카드는 사실과 같고 풀 수 있는 띠는 풀려 있다.
      R6 화면이 닿지 않는 끝 상태에서 저장 미확정인 효력을 주장하지 않는다.
      R7 (F3: 사용자가 다시 누른다) 화면이 닿는 끝 상태에서 원한 취소는 접수돼 있다.
"""
F12 = ["run", "vis", "dur", "mem", "cmd", "srv", "link", "wire", "b", "k", "want", "boot", "r2"]
IX12 = {n: i for i, n in enumerate(F12)}
INIT12 = (L, 0, 0, 1, 0, 1, 1, 0, 0, 0, 0, 1, 0)
BASE12 = dict(optimistic=False, eof_unknown=True, code4_checks_pending=True, board_aborting_effective_only=True,
              code0_cancelled=False, deadline=True, status_reread=True, vm_timer=True, server_tick=True,
              offline_demotes=True, pin_target=True, ignore_sighup=True, server_immortal=False, power_loss=True,
              f3=True)


def U12(s, **kw):
    t = list(s)
    for k, v in kw.items():
        t[IX12[k]] = v
    return tuple(t)


def card12(run, vis):
    return 5 if run == A else 6 if run == D else 1 if vis else 0


def trans12(s, c):
    run, vis, dur, mem, cmd, srv, link, wire, b, k, want, boot, r2 = s
    o = []
    E = lambda lab, **kw: o.append((lab, "env", U12(s, **kw)))
    P = lambda lab, **kw: o.append((lab, "prog", U12(s, **kw)))
    reach = link == 1 and srv == 1
    # ---- 안전(상태 술어) --------------------------------------------------
    if b == 2 and vis == 0:
        o.append(("검사", "env", "R1 띠는 '접수됨'인데 표지가 없다"))
    if (k == 5 and run != A) or (k == 6 and run != D):
        o.append(("검사", "env", "R2 카드의 끝 상태가 원장과 다르다"))
    if r2 == 2:
        o.append(("검사", "env", "R8 누르지 않은 다음 run 이 취소됐다"))
    # ---- 환경 -------------------------------------------------------------
    if b != 1 and wire == 0 and k == 0:
        if reach:
            E("user:화면에서 취소", want=1, wire=(1 if c["pin_target"] else 2), b=(2 if c["optimistic"] else 1))
        else:
            E("user:화면에서 취소(닿지 않음)", want=1, b=3)
    if cmd == 0 and run == L:
        E("other:V 의 터미널이나 폰이 af abort", cmd=1)
    if run == L and vis == 0 and cmd in (0, 1):
        E("run 이 완료됨(run.done)", run=D)
    if r2 == 0 and run in (A, D):
        E("같은 카드에 다음 run 이 시작됨", r2=1)
    if link == 1:
        kw = dict(link=0, wire=(0 if wire >= 3 else wire))
        if not c["ignore_sighup"] and cmd:
            kw["cmd"] = 0
        E("net:연결 끊김(가던 응답은 유실)", **kw)
        if wire in (1, 2):
            E("net:연결 끊김(가던 요청도 유실)", link=0, wire=0)
    else:
        E("net:연결 복구", link=1)
    if cmd:
        E("fault:V 의 중단 명령과 감시자가 죽음", cmd=0)
    if cmd == 1:
        E("fault:표지를 공개하지 못함(종료 코드 1·3)", cmd=0, wire=(6 if (reach and b == 1 and wire == 0) else wire))
    if cmd == 2:
        E("fault:디렉터리 fsync 실패(표지는 보인다)", cmd=3)
    if srv == 1 and not c["server_immortal"]:
        E("fault:V 의 Desk 서버가 죽음(가던 응답은 유실)", srv=0, wire=(0 if wire >= 3 else wire))
    if srv == 0:
        E("V 의 Desk 서버가 다시 뜸", srv=1)
    if boot > 0 and c["power_loss"]:
        keep = vis if (dur or run == A) else 0
        E("fault:V 전원 장애(프로세스 전부 죽음, 내려가지 않은 표지는 사라짐)",
          boot=boot - 1, cmd=0, mem=0, srv=0, wire=0, vis=keep, dur=(dur if keep else 0))
    # ---- 진행: V ----------------------------------------------------------
    if wire in (1, 2) and reach and cmd == 0:
        if wire == 2 and r2 == 1:
            P("V:--origin 이 가장 최근 요청(다음 run)을 찾아 취소", r2=2, wire=(3 if b == 1 else 0))
        elif run == A:
            P("V:요청 도착, 이미 run.aborted → 종료 코드 0", wire=(3 if b == 1 else 0))
        elif run == D and vis == 1:
            P('V:요청 도착, 완료된 run → 0 {"already":"done"}', wire=(7 if b == 1 else 0))
        else:
            P("V:요청 도착, af abort 시작", wire=0, cmd=1)
    if cmd == 1:
        P("V:commit gate 아래에서 link() 로 표지 공개", vis=1, cmd=2)
    if cmd == 2:
        P("V:같은 gate 아래에서 디렉터리 fsync (접수)", dur=1, cmd=3)
    if cmd == 3:
        resp = lambda code: (code if (reach and b == 1 and wire == 0) else wire)
        if run == L:
            P("V:범위 종료, run.aborted 기록 → 종료 코드 0(fsync 가 실패했었으면 4 intent_durability)",
              mem=0, run=A, cmd=0, wire=resp(3 if dur else 5), dur=1)
        else:
            P('V:완료된 run 의 범위 종료 → 0 {"already":"done"}', mem=0, cmd=0, wire=resp(7 if dur else 5))
        P("V:예산 소진 → 종료 코드 4(정리 남음)", cmd=0, wire=resp(4 if dur else 5))
    f2 = c["vm_timer"] or (c["server_tick"] and srv == 1)
    if vis == 1 and cmd == 0 and (mem or run == L or dur == 0) and f2:
        P("F2:범위 밖 후속 호출(상시 타이머, 서버의 주기 호출) → fsync 다시, 범위 종료, 승격",
          mem=0, dur=1, run=(A if run == L else run))
    # ---- 진행: C ----------------------------------------------------------
    if wire >= 3 and link == 1:
        if c["code0_cancelled"] and wire in (3, 7):
            P("C:[변이] 종료 코드 0 이면 표준 출력을 안 보고 카드를 '취소됨'으로", wire=0, b=2, k=5)
        elif wire == 3:
            P("C:응답 0 → 접수됨(카드는 board 가 바꾼다)", wire=0, b=2)
        elif wire == 4:
            P("C:응답 4(intent_durability 없음) → 접수됨", wire=0, b=2)
        elif wire == 5:
            P("C:응답 4(intent_durability) → " + ("효력 있음·저장 미확정" if c["code4_checks_pending"] else "[변이] 접수됨"),
              wire=0, b=(6 if c["code4_checks_pending"] else 2))
        elif wire == 6:
            P("C:응답 1·3 → 이번 요청 거절됨", wire=0, b=7)
        else:
            P("C:응답 0 already done → 띠 없음", wire=0, b=0)
    if b == 1 and c["deadline"]:
        P("C:요청 기한 만료 → 미확인(가던 응답은 버림)", b=3, wire=(0 if wire >= 3 else wire))
    if b == 1 and link == 1 and wire == 0 and cmd == 0:
        P("C:종료 코드 없이 닫힘 → " + ("미확인" if c["eof_unknown"] else "[변이] 접수됨"), b=(3 if c["eof_unknown"] else 2))
    if not reach and b == 6 and c["offline_demotes"]:
        P("C:닿지 않음 → '효력 있음'을 미확인으로 내림", b=3)
    if reach and c["status_reread"]:
        truth = card12(run, vis)
        if k != truth:
            P("C:board 반영(card_state)", k=truth)
        if run == A and (b in (3, 6) or (b == 0 and want == 1)):
            P("C:board 가 CANCELLED → 접수됨", b=2)
        elif run == D and b in (3, 6):
            P("C:board 가 완료 → 띠 없음", b=0)
        elif run == L and vis == 1 and b == 3:
            P("C:board 가 ABORTING → " + ("효력 있음·저장 미확정" if c["board_aborting_effective_only"] else "[변이] 접수됨"),
              b=(6 if c["board_aborting_effective_only"] else 2))
        elif run == L and vis == 0 and b == 6:
            P("C:board 에 표지 없음 → 미확인", b=3)
    if c["f3"] and not any(kind == "prog" for _, kind, _ in o):
        if b in (3, 7) and want == 1 and k == 0 and reach and wire == 0:
            P("F3:사용자가 다시 누름(같은 대상)", wire=(1 if c["pin_target"] else 2), b=1)
    return o


def sinks12(c):
    def sinks(s):
        run, vis, dur, mem, cmd, srv, link, wire, b, k, want, boot, r2 = s
        bad = []
        if vis == 1 and (mem or run == L or cmd or dur == 0):
            bad.append("R3")
        if b == 1:
            bad.append("R4")
        if link == 1 and srv == 1:
            if k != card12(run, vis) or b == 6 or (b == 3 and (vis == 1 or run != L)):
                bad.append("R5")
            if c["f3"] and want == 1 and vis == 0 and run == L:
                bad.append("R7")
        elif b == 6:
            bad.append("R6")
        return bad
    return sinks


def check12(name, kw, must=(), show=False):
    cfg = dict(BASE12, **kw)
    res = explore(trans12, INIT12, cfg, sinks12(cfg))
    ok = report(name, res, F12, not must, detail=show)
    got = set(n.split("(")[0] for n in found(res))
    missing = [m for m in must if m not in got]
    if must:
        print("    기대 성질 %s: %s" % (",".join(must), "나옴" if not missing else "!! 안 나옴"))
    return ok and not missing


def main12(show=False):
    ok = True
    print("== 모델 12: 원격 표면(클라이언트와 core 기계 사이의 끊김, 표지의 효력과 내구화, 대상 고정) ==")
    ok &= check12("설계(모든 장치 켬)", {})
    print("-- 겹침 확인: 꺼도 반례가 없어야 한다")
    ok &= check12("SIGHUP 무시 끔(F2 가 덮는다)", dict(ignore_sighup=False))
    ok &= check12("F3 없음(다시 누르지 않아도 R1–R6, R8)", dict(f3=False))
    ok &= check12("상시 타이머 끔 + 서버 불사 + 전원 장애 없음", dict(vm_timer=False, server_immortal=True, power_loss=False))
    print("-- 변이: 지정한 성질의 반례가 나와야 한다")
    muts = [
        (dict(optimistic=True), "remote_optimistic 보내자마자 '접수됨'", ("R1",)),
        (dict(eof_unknown=False), "remote_eof_accept 종료 코드 없는 종료를 접수로 봄", ("R1",)),
        (dict(code4_checks_pending=False), "remote_code4_durable 4 의 intent_durability 를 안 봄", ("R1",)),
        (dict(board_aborting_effective_only=False), "remote_aborting_durable ABORTING 을 접수로 봄", ("R1",)),
        (dict(code0_cancelled=True), "remote_code0_cancelled 종료 코드 0 을 '취소됨'으로 그림", ("R2",)),
        (dict(vm_timer=False), "remote_no_vm_timer 후속 호출이 Desk 서버뿐", ("R3",)),
        (dict(deadline=False), "remote_no_deadline 요청에 기한 없음", ("R4",)),
        (dict(status_reread=False), "remote_no_reread board 를 다시 읽지 않음", ("R5",)),
        (dict(offline_demotes=False), "remote_no_demote 끊겨도 '효력 있음'을 둠", ("R6",)),
        (dict(pin_target=False), "remote_retry_by_origin 대상을 고정하지 않음", ("R8",)),
    ]
    n = 0
    for kw, name, must in muts:
        good = check12(name, kw, must, show)
        n += 1 if good else 0
        ok &= good
    print("변이 검출: %d / %d" % (n, len(muts)))
    return ok


def main():
    allok = True
    P1 = ["I1", "I1b", "I2", "I3", "I4", "I5", "I6", "I7", "I10", "C", "L1", "L1e", "L1p", "L2"]
    term = lambda s: s[0] in (A, D)
    run1 = lambda cfg: explore(trans, INIT, cfg, sink_checks, cycle_class, term)
    tr = "--trace" in sys.argv
    print("== 모델 1: run 단위 취소·일시정지·재개 (7판: 멈춘 감시자, 후속 호출의 위치) ==")
    allok &= report("설계(모든 장치 켬, F2 성립)", run1(BASE), F, True, props=P1)
    print("-- 겹침 확인: 꺼도 반례가 없어야 하는 보조 장치")
    for kw, name in [(dict(guard=False), "감시자 끔(지연만 늘어난다)"),
                     (dict(pdeathsig=False), "PDEATHSIG 끔(고아 잎 규칙이 덮는다)"),
                     (dict(sup_watch=False), "감독자의 표지 감시 끔(후속 호출이 덮는다)"),
                     (dict(gate_recheck=False), "잎에 넣을 때의 게이트 재검사 끔(control 잎이 덮는다)"),
                     (dict(inleaf_no_guard=False), "잎 안의 af 가 감시자를 뗌(감시자의 유효성 확인이 덮는다)")]:
        allok &= report(name, run1(dict(BASE, **kw)), F, True)
    print("-- 고장 모델의 밖: 후속 af 호출·타이머가 한 번도 없을 때(진행 가정 F2 불성립)")
    NOF = dict(BASE, followup=False)
    allok &= report("후속 호출 없음. 감시자·감독자는 죽지 않는다고 가정", run1(dict(NOF, immortal=True)), F, True)
    allok &= report("후속 호출 없음 [고장 모델의 밖: 반례가 나와야 한다]", run1(NOF), F, False, detail=tr)
    allok &= report("  겹침: 감독자의 종료가 감시자·중단 명령에도 닿음(감독자가 이어받아 수렴한다)",
                    run1(dict(NOF, immortal=True, kill_only_leaf=False)), F, True)
    nf = 0
    for kw, name in [(dict(guard_waits=False), "  변이: 감시자가 명령보다 먼저 끝날 수 있음"),
                     (dict(sup_watch=False), "  변이: 감독자가 표지를 보지 않음")]:
        ok = report(name, run1(dict(NOF, immortal=True, **kw)), F, False, detail=tr)
        nf += 1 if ok else 0
        allok &= ok
    print("-- 변이: 장치를 끈다. 반례가 나와야 한다")
    muts = [
        (dict(spawn_gate=False), "실행 게이트 끔"),
        (dict(attempt_check=False), "게이트의 attempt 검사 끔"),
        (dict(single_check=False), "게이트의 단일 워커 검사 끔"),
        (dict(gate_intent_check=False), "게이트의 표지 확인 끔(승인 직전 재확인 포함)"),
        (dict(gate_recheck=False, control_leaf=False), "잎에 넣을 때의 재검사도 control 잎도 없음(범위 밖 af continue)"),
        (dict(commit_gate=False), "commit gate 끔(표지 확인과 rename 사이가 열림)"),
        (dict(recheck_under_lock=False), "조정이 lock 아래에서 다시 읽지 않음(낡은 조정)"),
        (dict(sweep_handover=False), "후속 호출의 sweep 이 감시자에게 인계하지 않음(2초만 시도)"),
        (dict(guard_progress=False), "감시자의 유효성 확인 끔(멈춘 감시자를 살아 있다고 보고 새로 떼지 않음)"),
        (dict(guard_progress=False, inleaf_no_guard=False, env_guard_stop=False),
         "잎 안의 af 가 뗀 감시자를 유효하다고 봄(감시자는 멈추지 않는 환경)"),
        (dict(control_leaf=False), "범위 밖에서 일하는 af 가 control 잎에 들어가지 않음"),
        (dict(cgroup=False), "cgroup 끔(프로세스 그룹만 종료)"),
        (dict(freeze=False, frozen_wait=False), "동결 끔"),
        (dict(frozen_wait=False), "동결 완료 대기 끔"),
        (dict(thaw=False), "기록 없는 동결 해제 끔"),
        (dict(busy_not_failure=False), "busy 를 실패로 처리"),
        (dict(refusal_not_failure=False), "게이트 거부를 실패로 처리"),
        (dict(live_orphan=False), "리뷰 변이 1: 고아 잎 정리 끔(게이트는 명세대로)"),
        (dict(die_with_host=False), "호스트가 죽어도 감독자가 남음"),
        (dict(holder_deadline=False), "오래 쥔 lock 보유자를 끝내지 않음"),
        (dict(intent=False), "취소 의사 표지 끔"),
        (dict(owner_evidence=False), "lock 보유자 확인 실패(표지는 있음. L1e 는 유지돼야 한다)"),
        (dict(owner_evidence=False, intent=False), "리뷰 변이 2: lock 을 못 잡으면 기록 없이 포기(종료 코드 3)"),
    ]
    caught = 0
    for kw, name in muts:
        ok = report(name, run1(dict(BASE, **kw)), F, False, detail=tr)
        caught += 1 if ok else 0
        allok &= ok
    print("모델 1 변이 검출: %d / %d" % (caught + nf, len(muts) + 2))
    print()
    print("== 모델 2: 프로젝트/전체 단위 보류 ==")
    c2 = lambda s: ([] if converged2(s) else ["C"])
    allok &= report("설계(모든 장치 켬)", explore(trans2, INIT2, BASE2, c2), F2, True)
    n2 = 0
    for key, name in [("start_gate", "af start 의 보류 검사 끔"),
                      ("spawn_gate", "실행 게이트의 보류 검사 끔"),
                      ("reconcile_anyone", "조정을 호스트만 함")]:
        ok = report(name, explore(trans2, INIT2, dict(BASE2, **{key: False}), c2), F2, False, detail=False)
        n2 += 1 if ok else 0
        allok &= ok
    print("모델 2 변이 검출: %d / 3" % n2)
    print()
    print("== 모델 3: 시작과 취소의 경합(요청 R, 동시 재시도, 다시 시작 R′, starter 사망) ==")
    allok &= report("설계(모든 장치 켬)", explore(trans3, INIT3, BASE3, sinks3), F3, True, props=["S1", "S2", "S3", "S5", "S6", "J", "C"])
    n3 = 0
    m3 = [("idempotent", "시작 멱등(요청 id 를 최종 확인에서 다시 봄) 끔"),
          ("tomb_check", "시작의 묘비 검사 끔"),
          ("by_origin", "취소 대상을 lock 밖에서 '가장 최근 run' 으로 정함(3판)"),
          ("requested_first", "start.requested 를 먼저 적지 않음"),
          ("journal_link", "요청에서 journal 을 찾을 수 없음(run id 를 요청에 적지 않음)"),
          ("sweep_sees_requests", "sweep·reconcile 이 genesis 없는 요청을 보지 않음(run 만 봄)"),
          ("start_scope", "시작 범위 없음(죽은 starter 의 후손이 되돌리기 뒤에 워크트리를 다시 만든다)"),
          ("start_scope_unique", "시작 범위의 이름이 요청마다 다르지 않음(요청 id 를 잘라 R 과 R′ 이 같은 cgroup 을 쓴다)")]
    for key, name in m3:
        ok = report(name, explore(trans3, INIT3, dict(BASE3, **{key: False}), sinks3), F3, False, detail=tr)
        n3 += 1 if ok else 0
        allok &= ok
    print("모델 3 변이 검출: %d / %d" % (n3, len(m3)))
    print()
    print("== 모델 4: 대기와 기한 ==")
    allok &= report("설계(모든 장치 켬)", explore(trans4, INIT4, BASE4, sinks4), F4, True, props=["I9", "C"])
    n4 = 0
    for key, name in [("deadlines", "대기 기한 끔"), ("close_on_stop", "멈춘 run 의 대기 항목을 닫지 않음")]:
        ok = report(name, explore(trans4, INIT4, dict(BASE4, **{key: False}), sinks4), F4, False, detail=False)
        n4 += 1 if ok else 0
        allok &= ok
    print("모델 4 변이 검출: %d / 2" % n4)
    print()
    allok &= main12(tr)
    print()
    print("결과: %s" % ("기대대로" if allok else "기대와 다른 항목 있음"))
    return 0 if allok else 1


if __name__ == "__main__":
    sys.exit(main())
