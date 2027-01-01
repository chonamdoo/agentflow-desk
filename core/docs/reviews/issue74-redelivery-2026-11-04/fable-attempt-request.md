사용자는 Claude 구독 로그인으로 Fable이 agentFlow #74를 Astra와 동일한 잣대로 독립 적대적 검토하기를 명시적으로 요청했다. 과거 AGENTS/handoff의 Fable 미사용 결정은 이번 검토에 한해 최신 사용자 지시가 대체한다. 제품 변경, 외부 쓰기, git commit/push, 네트워크 API 호출, 다른 모델·subagent 호출은 하지 마라. 파일은 읽기만 하고 결과는 최종 응답으로 반환하라. 승인된 검증 프로그램 실행은 아래 명령만 허용된다.

목표: 더 넓게 조사하지 말고 #74의 어떤 제안을 진행/수정/보류할지 판단하는 근거의 오류와 결정을 바꿀 반례를 찾아라. 기존 결론에 동의할 필요 없다. 새 finding이 없으면 없다고 하라. 기존 문서 경고를 새 제품 결함으로 포장하지 마라.

검토 루트 /workspace/reviews/issue74-depth-20261104
제품 clean checkout /workspace/reviews/issue74-depth-20261104/main
실제 실행 대상 main SHA 76653a015ca33abbc706f0d6d2e417d46ed17531
#74 과거 비교 SHA 2db5300ac565f9d5ceded549cbeb708ec8c3db86
동결 제품 SHA 4cb0eb9985d099eadcead62c6ab3f11fea13560c
작업브랜치2acf052와 기존 T4 미커밋6파일은 검토/실행 대상이 아니며 수정 금지.

1. 먼저 sources/article-tool.json 안의 Felix Rieseberg 글 전문을 읽고 전문가 방법, 원자료, 외부 판정기를 사용하는 접근을 적용하라. sources/issue74.md, origin468.md와 origin468-comment-*.md, 정본의 관련 절/동결 결정, #74 review/correction comment-6539351720.md와 comment-6539833264.md를 읽어 요구와 정정을 복원하라. 다른 source appendix는 탐색 지도로만 사용하고 모든 비교군 재감사하지 마라. 전체 제품 목표 선택/분해/병렬/다중CLI/컨텍스트/검증/개선을 보존하라.
2. REPORT.md, REPRODUCE.md, astra-notes.md, astra-final-audit.md의 주장을 출발 가설로만 보고 실제 lifecycle.rs/store.rs/interp.rs/main.rs와 raw artifacts를 대조하라. continue_receipt가 있다는 사실과 stable command/action receipt가 미구현이라는 사실을 혼동하지 마라.
3. 같은 논리 명령 ACK 유실/재전달 경계의 정상대조·kill전후·지연재전달·새명령 대조를 독립 실행하라. 명령:
python /workspace/reviews/issue74-depth-20261104/harness.py --out /workspace/reviews/issue74-depth-20261104/fable-independent-run
python /workspace/reviews/issue74-depth-20261104/protocol_model.py
python /workspace/reviews/issue74-depth-20261104/adversarial_raw_check.py
python /workspace/reviews/issue74-depth-20261104/temporal/verify_raw.py
이 명령은 임시fixture/결과 파일만 쓰고 제품은 바꾸지 않는다. 원본기록은 runs/local-1/, astra-independent-run/, temporal/case-*/temporal-artifacts/에 있다. 필요한 추가실험이 위 허용범위를 벗어나면 정확한 재현코드/입력/예상관측을 최종결과에 제시하면 부모가 독립 실행한다.
4. 선택한 경계에서 effect 1회, 원래 결과 반환, 다른 정상command 전진, Unknown/Conflict/Superseded의 의미를 분리하라. 모델29순차+4지정interleavings는 exhaustive proof가 아니며 bound_origin은 product 미구현이다. atomic_origin의 접수 후 다른command interleaving/pendingpayload 반례가 충분히 해결되었는지 더 강한 반례를 시도하라.
5. 실제 Temporal CLI1.10.0/Server1.32.2/PythonSDK1.35.0의 history/attempt/log와 local 재호출을 같은잣대로검사하라. Temporal유실은 af성공뒤retryableexception이며 packetdrop/worker죽음이 아니다. SQLitecache는 testdouble. productionA/C는 미구현이며 승자판정 금지. 같은host복구허용 vs HA필수 profile별조건을 구분하라.
6. 독립 판정기가 counts만으로 놓치는 identity/response/falseblock 문제, 실제업무oracle 미측정, 비용null, 숨긴실패/환경제약/선택편향을 검토하라. 원자료20fixture/continue35/kill4/replay20 계수는 Fable재실행 전 기준이다. 네재실행은 별도 집계하라.

최종 응답은 한국어 Markdown 보고서로 제출:
- 결론과 capability별 진행/수정/보류, 기존Astra와 의견차이
- 재현된 finding만 severity/조건/고정SHA파일줄/원시근거/최소변경/추천을뒤집을증거
- 실행한명령/통과·반례·미실행, 요청모델은Fable5.1(실제모델은CLI metadata로부모확인)
- 새finding없는부분과 실제코드/모델만/미지원/미측정 구분
- 정상경로차단과 contract_false_done/outcome_false_complete를분리
- 추가실험이필요하면가장작은반증실험1개
모델역할연기나설계문서재요약에머물지말고실제증거를검사하라.
