# 대응표 표 재생성기: python3 docs/regression-ledger/regen.py (저장소 루트에서). jsonl이 정본, md의 표 부분만 다시 쓴다.
import json, re
from collections import Counter, defaultdict
out='docs/regression-ledger/'
rows=[json.loads(l) for l in open(out+'v2-mapping.jsonl')]
s=open(out+'v2-mapping.md').read()
head=s.split('## 집계')[0]
esc=lambda x:(x or '').replace('|','\\|').replace('\n',' ')
fp=lambda r: ('—' if not r.get('first_pr') else (str(r['first_pr'])+(' (+'+'·'.join(map(str,r['later_prs']))+')' if r.get('later_prs') else '')))
order=['worktree-leader-isolation','hooks-host','approval-spec','evidence-recording','gates','routing','review-independence','skills-prompt','installer','installer-host','cleanup-archive','workflow-pin','publication-merge']
by=defaultdict(list)
for r in rows: by[r['area']].append(r)
areas=[a for a in order if a in by]+sorted(a for a in by if a not in order)
c=Counter(r['disp'] for r in rows); cs=Counter(r['stage'] for r in rows if r['disp'] in('유지','변경')); sub=Counter(r.get('sub') for r in rows if r.get('sub'))
L=[head.rstrip()+'\n','## 집계\n','| 처분 | 건수 |\n|---|---|']
for k in ['유지','변경','v1잔류','비해당','superseded']: L.append(f'| {k} | {c[k]} |')
L.append('\n| 단계(유지·변경) | 건수 |\n|---|---|')
for st in sorted(cs): L.append(f'| {st} | {cs[st]} |')
L.append('\n| 1단계 분할(packaging r1 K12) | 건수 |\n|---|---|')
for sb in sorted(sub): L.append(f'| {sb} | {sub[sb]} |')
L.append(f"\n설계 공백·충돌 표시: {sum(r['design_gap'] for r in rows)}건. 교차 리뷰: [`docs/reviews/v2-mapping-gpt61-sol.md`](../reviews/v2-mapping-gpt61-sol.md) 13건 반영(비고 `Codex 리뷰 #N`). packaging r1(v2.5): #158·#333·#329·#269·#279 변경, 1단계 행에 `1a`/`1b`(비고 `packaging r1`). midrun r1(v2.6, R11): 처분·단계·집계 불변, approval-spec·evidence-recording·hooks-host·worktree·routing·workflow-pin 행의 비고·guard 보강(비고 `midrun r1`; #162는 1b `prompt-context` 채택 시에만 조건부 변경, #375는 v1잔류 그대로). multi r1(v2.7, R12·R13): 처분·단계·집계 불변, hooks-host·worktree-leader-isolation·installer·evidence-recording·approval-spec·review-independence·gates 행의 비고·guard 보강(비고 `multi r1`; #295는 등급 거부 조건 삭제로 유지, #326 변경 그대로; 신규 GM1–GM6은 원장 번호 없음 → 정본 §18.2 G30–G33; ThinkRail 차용분은 #142·#144·#159·#152 비고). R14 r1(v2.8, skill-sources): 처분 변경 3건 — #109 변경(1a)·#181 변경(1b)·#233 변경(5); #166은 유지(r0 변경 철회); #95·#223·#385·#354·#4·#51·#150·#362·#232·#270·#228·#209 비고·guard 보강(비고 `R14 r1`). R15 r1(v2.9, skill-provisioning-verification): 처분 불변 — #236 변경 사유 추가(팀 선언 시 env 진단만); #238·#147·#10·#81·#130·#138·#286·#377·#382·#378·#295·#162·#370·#71·#135·#182·#255·#223·#300·#325 비고·guard 보강(비고 `R15 r1`). product-gaps r1(v2.9, holistic 리뷰 2건 통합): 처분 변경 1건 — **#331 비해당 → 유지(1a)**(kit CI 토큰 회귀 게이트); #389·#318·#358·#366·#260·#282·#206·#381·#119·#127·#178·#406·#244·#324·#365·#401 비고·guard 보강(비고 `product-gaps r1`). **v2.10**(개발 착수 차단 해소): 처분·단계·집계 불변 — `1a` 166행 전부에 `first_pr`(최초 담당 PR, 정본 §20.2 17 PR)·`later_prs`(후속 확장) 배정(열 `최초 PR`), #124(ledger lock은 run별 `runs/<id>/ledger.lock`)·#226(stale `index.lock`은 `continue --clear-stale-lock` 제품 경로) 비고 정정.\n")
for a in areas:
    rs=sorted(by[a],key=lambda r:r['n'])
    L.append(f'## {a} ({len(rs)})\n')
    L.append('| # | 계약 | 처분 | 단계 | 최초 PR | 설계 | v2 guard | 비고 |\n|---|---|---|---|---|---|---|---|')
    for r in rs:
        g=r['guard']; g='—' if not g or g=='—' else f'`{g}`'
        L.append(f"| [#{r['n']}](../../references/v1@b421c977/regression-ledger/ledger.md#L{r['ledger_line']}) | {esc(r['summary'])} | {r['disp']} | {r.get('sub') or (r['stage'] if r['stage'] is not None else '—')} | {fp(r)} | {esc(r['design_ref'])} | {esc(g)} | {'⚠ ' if r['design_gap'] else ''}{esc(r['note'])} |")
    L.append('')
open(out+'v2-mapping.md','w').write('\n'.join(L))
print(c, cs, sum(r['design_gap'] for r in rows))
