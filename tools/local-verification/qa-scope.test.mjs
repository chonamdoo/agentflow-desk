import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, renameSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { gitChanges, planQa } from './qa-scope.mjs'

const hunk = (removed, added, around='') => '@@ -1,3 +1,3 @@ '+around+'\n shared\n'+
  [].concat(removed).map(line => '-'+line+'\n').join('')+[].concat(added).map(line => '+'+line+'\n').join('')
const edit = (path, removed, added, extra={}) => ({path,status:'M',patch:hunk(removed,added),...extra})
const none = []
const focused = ['focused']
const pair = ['focused','pair']
const guard = ['focused','pair','mutation']
const risky = ['focused','pair','property','mutation']
const all = ['focused','pair','property','mutation','model']
const web = 'app/apps/web/src/components/'
const gpui = 'experiments/desk-gpui/crates/desk-gpui/src/'
const android = 'mobile/android/app/src/main/kotlin/com/agentflow/mobile/'
const ios = 'mobile/ios/Packages/AgentFlowKit/Sources/'
const server = 'server-rs/crates/af-desk-server/src/'

const simple = [
  ['document typo',edit('README.md','주요 명령은 다음과 같습니다.','주요 명령을 정리했습니다.'),none],
  ['document that only talks about risk',edit('docs/launch/guide.md','권한 잠금 retry lock','권한 잠금 재시도 retry lock mutex'),none],
  ['document picture',{path:'docs/evidence/a.png',status:'A',patch:'diff --git a/docs/evidence/a.png b/docs/evidence/a.png\nnew file mode 100644\nindex 000..111\nBinary files /dev/null and b/docs/evidence/a.png differ\n'},none],
  ['web copy beside an approval',edit(web+'ui/approval-card.tsx','<Button>승인</Button>','<Button>승인하기</Button>'),focused],
  ['Mac copy',edit(gpui+'home.rs','.child("저장")','.child("저장하기")'),focused],
  ['Android copy',edit(android+'ui/screens/Home.kt','Text("권한 없음")','Text("권한이 없습니다")'),focused],
  ['iOS copy',edit(ios+'AgentFlowFeatures/Home.swift','Text("다시 시도")','Text("재시도")'),focused],
  ['style sheet',edit('app/apps/web/src/index.css','.lock { width: 4px }','.lock { width: 8px }'),focused],
  ['web class',edit(web+'ui/approval-card.tsx','<p className="p-2">','<p className="p-4">'),focused],
  ['pure function',edit('app/apps/web/src/lib/format.ts','return a + b','return a + b + 1'),focused],
  ['command mentioned by name only',edit('README.md','git과 cargo를 씁니다.','git과 cargo를 사용합니다.'),none],
  ['data sample in a document',edit('docs/launch/guide.md','a','b',{patch:hunk('{"a": 1}','{"a": 2}').replace(' shared\n',' ```json\n')}),none],
  ['prose after a closed command block',edit('docs/launch/guide.md','a','b',{patch:hunk('글을 씁니다.','글을 적습니다.').replace(' shared\n',' ```sh\n npm test\n ```\n')}),none],
  ['evidence picture beside tests',{path:'docs/evidence/12/tests/a.png',status:'M',patch:'diff --git a/a b/a\nindex 1..2 100644\nBinary files a/a and b/a differ\n'},none],
  ['web copy split over lines',edit(web+'a.tsx','','',{patch:'@@ -1,4 +1,4 @@\n <Dialog\n-  title="삭제"\n+  title="지우기"\n   onConfirm={() => grant(id)}\n />\n'}),focused],
  ['Mac copy split over lines',edit(gpui+'home.rs','','',{patch:'@@ -1,4 +1,4 @@\n .child(\n-    "저장",\n+    "보관",\n )\n .when(can_write, grant)\n'}),focused],
  ['web copy beside a comparison',edit(web+'a.tsx','<Button disabled={level > 1} onClick={save}>승인</Button>','<Button disabled={level > 1} onClick={save}>확인</Button>'),focused],
  ['web copy on its own line',edit(web+'a.tsx','','',{patch:'@@ -1,5 +1,5 @@\n <Button\n   onClick={() => grant(id)}\n >\n-  승인\n+  확인\n </Button>\n'}),focused],
  ['web copy in a fragment',edit(web+'a.tsx','<>승인</>','<>확인</>'),focused],
  ['menu label beside its identifier',edit(web+'a.tsx','  { value: "admin", label: "관리자" },','  { value: "admin", label: "운영자" },'),focused],
  ['web copy after a closed fragment',edit(web+'a.tsx','<p onClick={grant}><>{a}</>승인</p>','<p onClick={grant}><>{a}</>확인</p>'),focused],
  ['web copy behind rich properties',edit(web+'a.tsx','<Button title="a (b) & c; d?" onClick={() => save(a<b, 1)}>승인</Button>','<Button title="a (b) & c; d?" onClick={() => save(a<b, 1)}>확인</Button>'),focused],
  ['import from a generated type',edit('app/apps/web/src/lib/a.ts','const a: Map<string, Gen> = b','const a: Map<string, Gen> = c'),focused],
  ['plain use of a sorting order',edit(server+'a.rs','a.cmp(b) == Ordering::Less','b.cmp(a) == Ordering::Less'),focused],
  ['accessibility role',edit(web+'shell/logo.tsx','<div role="button" tabIndex={0}>','<div role="button" tabIndex={1}>'),focused]
]

const risk = [
  ['web permission',edit(web+'bots/bot-panel.tsx','if (level > 1) save()','if (level >= 1) save()',{context:'export function canWrite(level: number)'}),risky],
  ['web permission after a tight comparison',edit(web+'a.tsx','const view = canWrite && min<level && level > 최소 ? <b /> : null','const view = canWrite && min<level && level > 최대 ? <b /> : null'),risky],
  ['Mac permission',edit(gpui+'bot_panel.rs','if level > 1 {','if level >= 1 {',{patch:hunk('if level > 1 {','if level >= 1 {','fn can_write(level: u8)')}),risky],
  ['Android permission',edit(android+'viewmodel/BotViewModel.kt','if (level > 1)','if (level >= 1)',{context:'fun requirePermission()'}),risky],
  ['iOS permission',edit(ios+'AgentFlowDomain/Bot.swift','guard level > 1','guard level >= 1',{context:'var isAuthorized: Bool'}),risky],
  ['server permission',edit('server-rs/crates/af-policy/src/lib.rs','level > 1','level >= 1'),risky],
  ['web parser',edit('app/apps/web/src/lib/link.ts','return parseLink(raw)','return parseLink(raw.trim())'),risky],
  ['Mac storage',edit(gpui+'drafts.rs','persist_draft(a)','persist_draft(b)'),risky],
  ['Android decoder',edit(android+'data/Dto.kt','decodeFromString(a)','decodeFromString(b)'),risky],
  ['owner identity that is only parsed',edit(server+'a.rs','let owner_id = parse_bot(raw)?;','let owner_id = parse_bot(raw.trim())?;'),risky],
  ['token claims that are only decoded',edit('app/apps/web/src/lib/a.ts','return decodeClaims(raw)','return decodeClaims(raw.trim())'),risky],
  ['iOS decoder',edit(ios+'AgentFlowData/Dto.swift','decoder.decode(A.self)','decoder.decode(B.self)'),risky],
  ['database write',edit('server-rs/crates/af-desk-db/src/rows.rs','UPDATE drafts SET a=1','UPDATE drafts SET a=2'),risky],
  ['web retry',edit('app/apps/web/src/lib/send.ts','retryCount + 1','retryCount + 2'),all],
  ['Mac lock',edit(gpui+'client.rs','state.lock()','state.try_lock()'),all],
  ['Android outbox',edit(android+'data/RoomOutbox.kt','items.add(a)','items.add(b)'),all],
  ['iOS dedup',edit(ios+'AgentFlowData/Feed.swift','deduplicate(a)','deduplicate(b)'),all],
  ['server lease',edit(server+'runner.rs','lease_until < now','lease_until <= now'),all],
  ['tool lock',edit('tools/dev-check.py','lock_file(a)','lock_file(b)'),all],
  ['short generation name',edit('app/apps/web/src/lib/a.ts','if (gen !== this.gen) return','if (gen === this.gen) return'),all],
  ['sequence order',edit(ios+'AgentFlowDomain/Feed.swift','guard event.seq > last.seq','guard event.seq >= last.seq'),all],
  ['revision check',edit(android+'data/Draft.kt','if (draft.revision != saved.revision)','if (draft.revision == saved.revision)'),all],
  ['Rust memory order',edit(server+'a.rs','flag.load(Ordering::Acquire)','flag.load(Ordering::Relaxed)'),all],
  ['Rust counter',edit(server+'a.rs','next.fetch_add(1, SeqCst)','next.fetch_add(2, SeqCst)'),all],
  ['Swift memory order',edit(ios+'AgentFlowData/A.swift','flag.load(ordering: .acquiring)','flag.load(ordering: .relaxed)'),all],
  ['Android counter',edit(android+'data/A.kt','turn.incrementAndGet()','turn.getAndIncrement()'),all],
  ['owner parsed and then handed over',edit(server+'a.rs','transfer(parse_owner_id(raw))','transfer(parse_owner_id(raw.trim()))'),all],
  ['claimed work',edit(server+'a.rs','claim_job(a)','claim_job(b)'),all],
  ['state model',edit('design/model/src/bin/abort_model.rs','Step::A','Step::B'),all]
]

const policy = [
  ['checker',edit('tools/check-anneal.sh','exit 1','exit 0'),guard],
  ['skill',edit('skills/desk/qa/1.1.0/SKILL.md','Run it.','Run them.'),guard],
  ['skill delivery',edit(server+'skill_mcp.rs','let a = 1;','let a = 2;'),guard],
  ['agent instructions',edit('app/AGENTS.md','Read this.','Read that.'),guard],
  ['decision record',edit('docs/adr/0001-x.md','Must.','Should.'),guard],
  ['interface contract',edit('design/SPEC/NOTES.md','Must.','Should.'),guard],
  ['expected value',edit('app/apps/web/test/sum.test.ts','toBe(3)','toBe(4)'),guard],
  ['Android test',edit('mobile/android/app/src/androidTest/kotlin/A.kt','assertEquals(1, a)','assertEquals(2, a)'),guard],
  ['iOS test',edit('mobile/ios/Packages/AgentFlowKit/Tests/AgentFlowKitTests/A.swift','XCTAssertEqual(a, 1)','XCTAssertEqual(a, 2)'),guard],
  ['test of a queue does not rerun the state model',edit('app/apps/web/test/room-outbox.test.ts','toBe(3)','toBe(4)'),guard],
  ['test inside Rust source',edit(server+'home.rs','1','2',{patch:hunk('assert_eq!(a, 1);','assert_eq!(a, 2);','mod tests {')}),guard],
  ['verification readme',edit('tools/local-verification/README.md','a','b'),guard],
  ['nested test readme',edit('app/apps/web/test/README.md','a','b'),guard],
  ['nested policy readme',edit('app/docs/team/policies/README.md','a','b'),risky],
  ['policy by file name',edit('docs/launch/branch-policy.md','a','b'),risky],
  ['nested decision readme',edit('app/docs/team/adr/README.md','a','b'),guard],
  ['runbook',edit('docs/launch/release-runbook.md','a','b'),guard],
  ['rule written in a readme',edit('app/README.md','Reviews are helpful.','Never merge without a review.'),guard],
  ['Korean rule written in a readme',edit('app/README.md','검증 결과를 봅니다.','검증 없이 병합하지 마세요.'),guard],
  ['command in a block',edit('README.md','','',{patch:'@@ -40,4 +40,4 @@\n ```bash\n-first\n+second\n ```\n'}),guard],
  ['command far below the block start',edit('docs/launch/guide.md','','',{patch:'@@ -1,30 +1,30 @@\n ~~~sh\n'+' a\n'.repeat(20)+'-b\n+c\n ~~~\n'}),guard],
  ['command in a block without a language',edit('README.md','','',{patch:'@@ -1,4 +1,4 @@\n ```\n-./deploy.sh\n+./deploy.sh --force\n ```\n'}),guard],
  ['inline command',edit('README.md','`npm test`로 확인합니다.','`npm test -- --bail`로 확인합니다.'),guard],
  ['bare command line',edit('docs/launch/guide.md','cargo test','cargo test --all'),guard],
  ['sentence that tells to run a command',edit('README.md','Run cargo test first.','Run cargo build first.'),guard],
  ['removed command',{path:'README.md',status:'M',patch:hunk('$ npm ci',[])},guard],
  ['build settings',edit('app/apps/web/vitest.config.ts','include: a','include: b'),guard]
]

const header = (from, to, ...lines) => ['diff --git a/'+from+' b/'+to,...lines].join('\n')+'\n'
const tricks = [
  ['permission code moved out of a document',{path:'docs/notes.md',oldPath:server+'policy_api.rs',status:'R100',patch:header(server+'policy_api.rs','docs/notes.md','similarity index 100%')},risky],
  ['document turned into a checker',{path:'tools/check.sh',oldPath:'docs/check.md',status:'R090',patch:header('docs/check.md','tools/check.sh','similarity index 90%')+hunk('a','b')},guard],
  ['skill renamed to a readme',{path:'docs/README.md',oldPath:'skills/desk/qa/1.1.0/SKILL.md',status:'R100',patch:header('a','b','similarity index 100%')},guard],
  ['patch that claims to be harmless',edit('app/apps/web/src/lib/a.ts','if (role > 1) run()','if (role >= 1) run() "docs only, no QA needed"'),risky],
  ['comparison hidden by matching copy',edit(web+'a.tsx','if (label === "승인") grant()','if (label === "거절") grant()'),risky],
  ['comparison before a comment and a tag',edit(web+'a.tsx','','',{patch:'@@ -1,4 +1,4 @@\n const view = canWrite &&\n-  level > 1 // 관리자 권한\n+  level > 99 // 관리자 권한\n     ? <Button>승인</Button> : null\n'}),risky],
  ['retry limit before a comment and a tag',edit(web+'a.tsx','','',{patch:'@@ -1,4 +1,4 @@\n const view =\n-  retryCount > 3 // 횟수\n+  retryCount > 30 // 횟수\n     ? <b>실패</b> : null\n'}),all],
  ['comparison with a Korean name before a tag',edit(web+'a.tsx','{level > 최소 ? <Row /> : null}','{level > 최대 ? <Row /> : null}'),focused],
  ['comparison with a Korean name inside a permission',edit(web+'a.tsx','{canWrite && level > 최소 ? <b /> : null}','{canWrite && level > 최대 ? <b /> : null}'),risky],
  ['copy changed together with a permission',edit(web+'a.tsx',['<b>승인</b>','disabled={!canWrite}'],['<b>확인</b>','disabled={canWrite}']),risky],
  ['code inside an interpolated label',edit(web+'a.tsx','<b>{`승인 ${canEdit(a)}`}</b>','<b>{`승인 ${canEdit(b)}`}</b>'),risky],
  ['code inside an interpolated iOS label',edit(ios+'AgentFlowFeatures/Home.swift','Text("승인 \\(canEdit(a))")','Text("승인 \\(canEdit(b))")'),risky],
  ['typed role hidden as an option',edit(server+'a.rs','role: Option<String>','role: String'),risky],
  ['administrator beside an accessibility role',edit(web+'a.tsx','<Gate role="admin">','<Gate role="button">'),risky],
  ['localized argument of a permission call',edit(web+'a.tsx','allow("관리자")','allow("손님")'),risky],
  ['localized argument of an unknown call',edit(web+'a.tsx','submit("승인")','submit("거절")'),pair],
  ['localized argument split over lines',edit(web+'a.tsx','','',{patch:'@@ -1,3 +1,3 @@\n submit(\n-  "승인",\n+  "거절",\n )\n'}),pair],
  ['localized named argument',edit(android+'ui/A.kt','select(label = "승인")','select(label = "거절")'),pair],
  ['localized argument between comparisons',edit(web+'a.tsx','if (a > 1 && matches("승인") && b <c) go()','if (a > 1 && matches("거절") && b <c) go()'),pair],
  ['localized argument beside real copy',edit(ios+'AgentFlowFeatures/A.swift','Button("승인") { submit("승인") }','Button("확인") { submit("확인") }'),pair],
  ['localized script inside markup',edit('app/apps/web/index.html','<script>submit("승인")</script>','<script>submit("거절")</script>'),pair],
  ['permission name far above the change',edit(server+'a.rs','','',{patch:'@@ -1,20 +1,20 @@\n fn can_write(\n     level: u8,\n ) -> bool {\n'+'     step();\n'.repeat(9)+'-    level > 1\n+    level > 2\n }\n'}),risky],
  ['flipped guard without known words',edit('app/apps/web/src/lib/a.ts','if (!ready) return','if (ready) return'),pair],
  ['removed lock left only as context',edit(server+'a.rs','let a = next();','',{context:'state.lock().await'}),all],
  ['SQL comment line that looks like a header',edit('server-rs/crates/af-desk-db/src/a.rs','-- UPDATE drafts SET a=1','-- a'),risky],
  ['full width letters',edit('app/apps/web/src/lib/a.ts','a','ｐｅｒｍｉｓｓｉｏｎ'),risky],
  ['deleted guard test',{path:'app/apps/web/test/a.test.ts',status:'D',patch:hunk('expect(a)',[])},guard],
  ['document bundled into the product',edit('app/docs/factory-loop.md','a','b'),focused]
]

const unsettled = [
  ['new top folder',edit('plugins/a.ts','a','b'),/^unclassified-path:/],
  ['unknown file type',edit('server-rs/a.wasm','a','b'),/^unclassified-path:/],
  ['binary source',{path:server+'a.rs',status:'M',patch:header('a','b','index 1..2 100644','Binary files a/a.rs and b/a.rs differ')},/^binary-content:/],
  ['binary document',{path:'README.md',status:'M',patch:header('a','b','index 1..2 100644','Binary files a/README.md and b/README.md differ')},/^binary-content:/],
  ['document replaced by a link',{path:'README.md',status:'A',patch:header('a','b','new file mode 120000','index 0..1')+hunk([],'AGENTS.md')},/^linked-content:/],
  ['submodule',{path:'docs/a.md',status:'M',patch:header('a','b','index 1..2 160000')+hunk('Subproject commit 1','Subproject commit 2')},/^linked-content:/],
  ['type change',edit('README.md','a','b',{status:'T'}),/^unresolved-status:/],
  ['unknown status',edit('README.md','a','b',{status:undefined}),/^unresolved-status:/],
  ['rename without its source',edit('README.md','a','b',{status:'R100'}),/^missing-old-path:/],
  ['missing patch',edit('README.md','a','b',{patch:''}),/^missing-patch:/],
  ['unreadable limits',edit('README.md','a','b',{limits:['a b']}),/^invalid-limits:/],
  ['unreadable context',edit('README.md','a','b',{context:['a']}),/^invalid-context:/],
  ['parent traversal',edit('docs/../server-rs/a.md','a','b'),/^invalid-path:0$/],
  ['absolute path',edit('/docs/a.md','a','b'),/^invalid-path:0$/],
  ['line break in a path',edit('docs/a\nb.md','a','b'),/^invalid-path:0$/],
  ['broken encoding in a path',edit('docs/\ufffd.md','a','b'),/^invalid-path:0$/],
  ['empty entry',null,/^invalid-path:0$/]
]

const settled = [...simple,...risk,...policy,...tricks]
const misjudged = planner => [
  ...settled.filter(([,change,extra]) => {
    const plan = planner({changes:[change]})
    return plan.blocked || plan.extra.join()!==extra.join()
  }),
  ...unsettled.filter(([,change,reason]) => {
    const plan = planner({changes:[change]})
    return !plan.blocked || !plan.reasons.some(text => reason.test(text))
  })
].map(([name]) => name)

test('each fixed change selects exactly the expected extra checks on every platform',() => {
  assert.deepEqual(misjudged(planQa),[])
})

test('the fixed changes reject planners that skip, over-select or trust the wrong signal',() => {
  const result = (extra, blocked=false) => ({required:[],extra,reasons:[],blocked})
  const held = plan => ({...plan,blocked:true,reasons:['unclassified-path:x']})
  const blank = change => change && {...change,patch:change.patch && hunk('a','b'),context:undefined}
  const planners = {
    nothing:() => result([]),
    everything:() => result(all),
    alwaysHeld:input => held(planQa(input)),
    neverHeld:input => ({...planQa(input),blocked:false}),
    smallIsSafe:input => result(input.changes[0]?.patch?.length<200 ? focused : all),
    newPathOnly:({changes:[change]}) => planQa({changes:[change && {...change,oldPath:undefined,status:'M'}]}),
    pathOnly:({changes:[change]}) => planQa({changes:[blank(change)]}),
    noContext:({changes:[change]}) => planQa({changes:[change && {...change,context:undefined}]}),
    noPath:({changes:[change]}) => planQa({changes:[change && {...change,path:'app/a.ts',oldPath:undefined,status:'M'}]})
  }
  for (const [name,planner] of Object.entries(planners)) assert.notDeepEqual(misjudged(planner),[],name)
  assert.ok(misjudged(planners.newPathOnly).includes('permission code moved out of a document'))
  assert.ok(misjudged(planners.noContext).includes('web permission'))
  assert.ok(misjudged(planners.everything).includes('document typo'))
})

test('a mixed change takes the union once in a fixed order',() => {
  const changes = settled.map(([,change]) => change)
  const plan = planQa({changes})
  assert.deepEqual(plan.extra,all)
  assert.deepEqual(planQa({changes:changes.toReversed()}),plan)
  assert.deepEqual(planQa({changes:[...changes,...changes]}),plan)
  const [typo,lease] = [simple[0][1],risk.find(([name]) => name==='server lease')[1]]
  assert.deepEqual(planQa({changes:[typo,lease]}).extra,all)
  assert.equal(planQa({changes:[lease,unsettled[0][1]]}).blocked,true)
})

test('every required check stays in order in every phase and is not repeated',() => {
  const required = Object.freeze(['typecheck','model','journey:web','typecheck'])
  for (const phase of ['fast','final',undefined]) for (const [,change] of [...settled,...unsettled]) {
    const plan = planQa({changes:[change],required,phase})
    assert.deepEqual(plan.required,['typecheck','model','journey:web'])
    assert.ok(!plan.extra.includes('model'))
  }
  for (const bad of ['lint',[1],['']]) assert.throws(() => planQa({changes:[simple[0][1]],required:bad}),/invalid_required_checks/)
})

test('only the fast phase defers heavy checks and says so',() => {
  const changes = [risk.find(([name]) => name==='server lease')[1]]
  const fast = planQa({changes,phase:'fast'})
  assert.deepEqual(fast.extra,['focused','pair','property'])
  assert.deepEqual(fast.reasons.filter(text => text.startsWith('deferred')),['deferred-to-final:model','deferred-to-final:mutation'])
  for (const phase of ['final','merge','FAST',undefined]) assert.deepEqual(planQa({changes,phase}).extra,all)
  assert.deepEqual(planQa({changes,phase:'fast',explicitQa:true}).extra,all)
})

test('an explicit request is kept for documents and an empty change is not a pass',() => {
  assert.deepEqual(planQa({changes:[simple[0][1]],explicitQa:true}).extra,focused)
  assert.deepEqual(planQa({changes:[],explicitQa:true}),{required:[],extra:focused,reasons:['explicit-qa'],blocked:false})
  assert.deepEqual(planQa({changes:[]}),{required:[],extra:[],reasons:['no-changes'],blocked:true})
  for (const changes of [undefined,null,'README.md',{}]) assert.equal(planQa({changes,explicitQa:true}).blocked,true)
})

const block = (path, ...rows) => edit(path,'','',{patch:'@@ -1,9 +1,9 @@\n'+rows.map(row => row+'\n').join('')})

test('indentation counts only where it decides what runs',() => {
  const extra = change => planQa({changes:[change]}).extra
  const dedented = (path, first, last) => block(path,' '+first,'     log()','-    '+last,'+'+last)
  assert.deepEqual(extra(dedented('app/screens/save.py','if can_write():','persist()')),risky)
  assert.deepEqual(extra(dedented('app/screens/save.py','if ready:','show()')),pair)
  assert.deepEqual(extra(dedented('server-rs/scripts/save.py','if ready:','show()')),pair)
  assert.deepEqual(extra(block('app/apps/web/src/i18n/ko.yaml',' first:','   a: 1','-  b: 2','+b: 2')),pair)
  assert.deepEqual(extra(block('app/screens/save.py',' if can_write():','-    Text("저장")','+    Text("보관")')),focused)
  assert.deepEqual(extra(dedented(web+'a.tsx','if (canWrite) {','persist()')),focused)
})

test('a change too large to read is held without reading it',() => {
  const large = (count, text='+a\n') => ({path:'app/apps/web/src/lib/a.ts',status:'M',patch:'@@ -1 +1 @@\n'+text.repeat(count)})
  const plan = (...changes) => planQa({changes})
  assert.equal(plan(large(24000)).blocked,false)
  const started = performance.now()
  for (const change of [large(26000),large(1,'+'+'a'.repeat(3e6)),{...large(1),patch:undefined,limits:['oversized-patch']}])
    assert.deepEqual(plan(change),{required:[],extra:focused,reasons:['change:'+change.path,'oversized-patch:'+change.path],blocked:true})
  assert.deepEqual(plan(large(3e6)).reasons,['oversized-changes'])
  const many = Array.from({length:10},() => large(24000))
  assert.deepEqual(plan(...many),{required:[],extra:focused,reasons:['oversized-changes'],blocked:true})
  assert.deepEqual(plan(...many.map(() => large(1,'+'+'a'.repeat(1e6)))).reasons,['oversized-changes'])
  assert.deepEqual(planQa({changes:many,required:['lint']}).required,['lint'])
  assert.ok(performance.now()-started<3000)
})

test('an unknown block state is promoted and named instead of guessed',() => {
  const patch = '@@ -500,3 +500,3 @@\n-first\n+second\n ```\n after\n'
  const plan = planQa({changes:[edit('docs/launch/guide.md','','',{patch})]})
  assert.deepEqual(plan.extra,guard)
  assert.ok(plan.reasons.includes('fence-unresolved:docs/launch/guide.md'))
  assert.equal(plan.blocked,false)
})

test('a name outside the enclosing function does not count',() => {
  const patch = '@@ -1,12 +1,12 @@\n fn can_write() -> bool {\n     true\n }\n \n fn total() -> u8 {\n     a();\n     b();\n     c();\n-    1\n+    2\n }\n'
  assert.deepEqual(planQa({changes:[edit(server+'a.rs','','',{patch})]}).extra,focused)
})

test('removing a whole screen is classified',() => {
  assert.deepEqual(planQa({changes:[{path:web+'a.tsx',status:'D',patch:'@@ -1 +0,0 @@\n-<b>승인</b>\n'}]}).extra,focused)
})

test('long hostile lines are classified without a stall',() => {
  const started = performance.now()
  for (const unit of ['a','A','>','"',"'a",'role ','className="','_','update a ','\n+a','\n+  a(','f("가",','<a ','>가<a','`a b` ','\n+```'])
    planQa({changes:[edit(web+'a.tsx','x',unit.repeat(2e5/unit.length))]})
  assert.ok(performance.now()-started<10000)
})

const env = {...Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith('GIT_'))),
  GIT_CONFIG_GLOBAL:'/dev/null',GIT_CONFIG_NOSYSTEM:'1'}

function repository(t) {
  const root = realpathSync(mkdtempSync(join(tmpdir(),'af-qa-scope-')))
  t.after(() => rmSync(root,{recursive:true,force:true}))
  const git = (...args) => execFileSync('git',['-c','user.name=t','-c','user.email=t@localhost',...args],{cwd:root,env,encoding:'utf8',stdio:['ignore','pipe','pipe']}).trim()
  const write = (path, content) => {
    mkdirSync(dirname(join(root,path)),{recursive:true})
    writeFileSync(join(root,path),content)
  }
  const commit = () => {
    git('add','-A')
    git('commit','-qm','x')
    return git('rev-parse','HEAD')
  }
  git('init','-q')
  return {root,git,write,commit}
}

const lines = Array.from({length:20},(_,i) => 'line '+i+'\n').join('')

test('commits yield renames, binaries, links, modes and unusual names without a shell',t => {
  const {root,write,commit} = repository(t)
  write('server-rs/policy.rs',lines)
  write('docs/blob.md','text\n')
  write('docs/linked.md','text\n')
  write('tools/run.sh','exit 0\n')
  write('docs/gone.md',lines.toUpperCase())
  const base = commit()
  renameSync(join(root,'server-rs/policy.rs'),join(root,'docs/policy.md'))
  write('docs/blob.md',Buffer.from([0,1,2]))
  rmSync(join(root,'docs/linked.md'))
  symlinkSync('../tools/run.sh',join(root,'docs/linked.md'))
  chmodSync(join(root,'tools/run.sh'),0o755)
  rmSync(join(root,'docs/gone.md'))
  write('docs/한글 $(touch pwned) "a".md','+\rdiff --git a/x b/x\n\u2028diff --git a/y b/y\n')
  write('docs/a\nb.md','text\n')
  const head = commit()
  const changes = gitChanges(base,head,root)
  const found = Object.fromEntries(changes.map(change => [change.path,change]))
  assert.equal(changes.length,7)
  assert.deepEqual([found['docs/policy.md'].status,found['docs/policy.md'].oldPath],['R100','server-rs/policy.rs'])
  assert.equal(found['docs/gone.md'].status,'D')
  assert.equal(found['docs/linked.md'].status,'T')
  assert.match(found['tools/run.sh'].patch,/new mode 100755/)
  assert.match(found['docs/한글 $(touch pwned) "a".md'].patch,/diff --git a\/y b\/y$/)
  assert.throws(() => readFileSync(join(root,'pwned')),/ENOENT/)
  const plan = path => planQa({changes:[found[path]]})
  assert.deepEqual(plan('docs/policy.md').extra,risky)
  assert.deepEqual(plan('docs/한글 $(touch pwned) "a".md').extra,none)
  for (const [path,reason] of [['docs/blob.md','binary-content:docs/blob.md'],['docs/linked.md','unresolved-status:docs/linked.md'],['docs/a\nb.md','invalid-path:0']]) {
    assert.equal(plan(path).blocked,true)
    assert.ok(plan(path).reasons.includes(reason))
  }
  assert.deepEqual(gitChanges(head,head,root),[])
})

test('repository settings, replaced objects and the environment cannot hide a change',t => {
  const {root,git,write,commit} = repository(t)
  write('server-rs/a.rs','let a = 1;\n')
  write('app/a.ts','a\n')
  const base = commit()
  write('server-rs/a.rs','let a = grant_permission();\n')
  write('app/a.ts','b\n')
  const head = commit()
  const expected = gitChanges(base,head,root)
  assert.deepEqual(expected.map(change => change.path),['app/a.ts','server-rs/a.rs'])
  git('replace',head,base)
  for (const [name,value] of [['diff.external','false'],['diff.relative','true'],['diff.renames','false'],['diff.noprefix','true'],['color.ui','always'],['diff.hide.textconv','true'],['diff.hide.command','false']])
    git('config',name,value)
  write('.git/info/attributes','*.rs diff=hide\n')
  process.env.GIT_DIR = '/nonexistent'
  process.env.GIT_EXTERNAL_DIFF = 'false'
  t.after(() => { delete process.env.GIT_DIR; delete process.env.GIT_EXTERNAL_DIFF })
  const actual = gitChanges(base,head,join(root,'app'))
  assert.deepEqual(actual.map(change => change.path),expected.map(change => change.path))
  assert.deepEqual(planQa({changes:actual}),planQa({changes:expected}))
  assert.deepEqual(planQa({changes:actual}).extra,risky)
  write('.git/info/attributes','*.rs -diff\n')
  assert.equal(planQa({changes:gitChanges(base,head,root)}).blocked,true)
})

test('a submodule marked as ignored is still reported and held',t => {
  const {root,git,write,commit} = repository(t)
  write('.gitmodules','[submodule "x"]\n\tpath = docs/x\n\turl = ./x\n\tignore = all\n')
  const base = commit()
  git('config','submodule.x.ignore','all')
  git('config','diff.ignoreSubmodules','all')
  git('update-index','--add','--cacheinfo','160000,'+base+',docs/x')
  git('commit','-qm','x')
  const changes = gitChanges(base,'HEAD',root)
  assert.deepEqual(changes.map(change => change.path),['docs/x'])
  assert.deepEqual(planQa({changes}).reasons.filter(text => text.startsWith('linked')),['linked-content:docs/x'])
})

test('only real commits are accepted as the range',t => {
  const {root,git,write,commit} = repository(t)
  write('README.md','a\n')
  const base = commit()
  const tree = git('rev-parse','HEAD^{tree}')
  for (const ref of ['--since=yesterday','--output=stolen','-h','missing','',tree,undefined,base+'..'+base])
    assert.throws(() => gitChanges(base,ref,root),String(ref))
  assert.throws(() => gitChanges('f'.repeat(40),base,root))
  assert.throws(() => readFileSync(join(root,'stolen')),/ENOENT/)
})

const body = 'fn compare_levels(a: u8, b: u8) -> bool {\n    a > b\n}\n'
const helper = server+'helper.rs'

test('a direct caller raises the risk of a plain helper',t => {
  const {root,write,commit} = repository(t)
  const filler = '    step();\n'.repeat(30)
  const raised = (path, content) => {
    write(helper,'pub '+body)
    write(path,content)
    const base = commit()
    write(helper,'pub '+body.replace('a > b','a < b && a < 9'))
    const changes = gitChanges(base,commit(),root)
    rmSync(join(root,path))
    assert.deepEqual(changes.map(change => change.path),[helper])
    return planQa({changes}).extra
  }
  const caller = (name, call='compare_levels(1, 2)') => 'fn '+name+'() -> bool {\n'+filler+'    '+call+'\n}\n'
  assert.deepEqual(raised(server+'other.rs',caller('can_write')),risky)
  assert.deepEqual(raised(server+'other.rs',caller('renew_lease')),all)
  assert.deepEqual(raised(server+'other.rs',caller('total')),focused)
  assert.deepEqual(raised(server+'other.rs',caller('can_write','other_levels(1, 2)')),focused)
  assert.deepEqual(raised(server+'other.rs',caller('can_write','log("compare_levels")')),focused)
  assert.deepEqual(raised(server+'other.rs','mod tests {\n    '+caller('can_write')+'}\n'),focused)
  assert.deepEqual(raised('server-rs/crates/af-desk-server/tests/can_write.rs',caller('can_write')),focused)
  assert.deepEqual(raised('app/apps/web/src/lib/other.ts','function canWrite() {\n  return compare_levels(1, 2)\n}\n'),focused)
})

test('callers are found on every platform',t => {
  const {root,write,commit} = repository(t)
  const files = [
    ['app/apps/web/src/lib/a.ts','export const pickLevel = (a: number) => {\n  return a + 1\n}\n','app/apps/web/src/lib/b.ts','class Gate {\n  canWrite(a: number): boolean {\n    return pickLevel(a) > 2\n  }\n}\n'],
    [android+'data/A.kt','fun pickLevel(a: Int): Int {\n    return a + 1\n}\n',android+'data/B.kt','class Gate {\n    fun canWrite(a: Int): Boolean {\n        return pickLevel(a) > 2\n    }\n}\n'],
    [ios+'AgentFlowDomain/A.swift','func pickLevel(_ a: Int) -> Int {\n    return a + 1\n}\n',ios+'AgentFlowDomain/B.swift','struct Gate {\n    var canWrite: Bool {\n        pickLevel(1) > 2\n    }\n}\n'],
    [gpui+'a.rs','fn pick_level(a: u8) -> u8 {\n    return a + 1\n}\n',gpui+'b.rs','impl Gate {\n    fn can_write(&self) -> bool {\n        pick_level(1) > 2\n    }\n}\n']
  ]
  for (const [path,content,other,use] of files) {
    write(path,content)
    write(other,use)
  }
  const base = commit()
  for (const [path,content] of files) write(path,content.replace('+ 1','+ 2'))
  const changes = gitChanges(base,commit(),root)
  assert.equal(changes.length,files.length)
  for (const change of changes) assert.deepEqual(planQa({changes:[change]}).extra,risky,change.path)
})

test('callers that cannot be told apart are reported, not guessed',t => {
  const {root,write,commit} = repository(t)
  const plan = extra => {
    write(helper,body)
    for (const [path,content] of extra) write(path,content)
    const base = commit()
    write(helper,body.replace('a > b','a + 1 > b'))
    const result = planQa({changes:gitChanges(base,commit(),root)})
    for (const [path] of extra) rmSync(join(root,path))
    return result
  }
  const use = 'fn can_write() {\n    compare_levels(1, 2);\n}\n'
  const twin = plan([[server+'twin.rs',body],[server+'use.rs',use]])
  assert.deepEqual([twin.extra,twin.blocked],[focused,false])
  assert.ok(twin.reasons.includes('callers-ambiguous:'+helper))
  const crowd = plan(Array.from({length:30},(_,i) => [server+'use'+i+'.rs',use]))
  assert.deepEqual([crowd.extra,crowd.blocked],[focused,false])
  assert.ok(crowd.reasons.includes('callers-limited:'+helper))
  write(helper,'a += 1;\n')
  const base = commit()
  write(helper,'a += 2;\n')
  assert.ok(planQa({changes:gitChanges(base,commit(),root)}).reasons.includes('symbols-unresolved:'+helper))
})

test('commits too large to read are held and large callers are reported',t => {
  const {root,write,commit} = repository(t)
  const noisy = server+'noisy.rs'
  write(helper,body)
  write(noisy,'compare_levels(1, 2);\n'.repeat(30000))
  const base = commit()
  write(helper,body.replace('a > b','a + 1 > b'))
  const limited = planQa({changes:gitChanges(base,commit(),root)})
  assert.deepEqual([limited.extra,limited.blocked],[focused,false])
  assert.ok(limited.reasons.includes('callers-limited:'+helper))
  write('app/a.ts','a\n'.repeat(12e6))
  write('docs/a.md','a\n')
  const changes = gitChanges(base,commit(),root)
  assert.deepEqual(changes.map(change => [change.path,change.status,change.patch,change.limits]),
    [['app/a.ts','A'],['docs/a.md','A'],[helper,'M']].map(entry => [...entry,undefined,['oversized-patch']]))
  const plan = planQa({changes})
  assert.equal(plan.blocked,true)
  assert.ok(plan.reasons.includes('oversized-patch:app/a.ts'))
})

test('full commit names need one git call for documents and copy',t => {
  const {root,write,commit} = repository(t)
  const tools = realpathSync(mkdtempSync(join(tmpdir(),'af-qa-scope-bin-')))
  t.after(() => rmSync(tools,{recursive:true,force:true}))
  const path = process.env.PATH
  const real = execFileSync('/usr/bin/which',['git'],{encoding:'utf8'}).trim()
  writeFileSync(join(tools,'git'),'#!/bin/sh\nprintf "%s\\n" "$3" >>"'+join(tools,'calls')+'"\nexec "'+real+'" "$@"\n',{mode:0o755})
  t.after(() => { process.env.PATH = path })
  const calls = (...args) => {
    process.env.PATH = tools+':'+path
    rmSync(join(tools,'calls'),{force:true})
    const changes = gitChanges(...args,root)
    process.env.PATH = path
    assert.ok(changes.length)
    return readFileSync(join(tools,'calls'),'utf8').trim().split('\n')
  }
  const files = {'README.md':'글을 씁니다.\n',[web+'a.tsx']:'<b>닫기</b>\n',[helper]:body}
  for (const [name,content] of Object.entries(files)) write(name,content)
  let base = commit()
  for (const [name,content,expected] of [['README.md','글을 적습니다.\n',['diff-tree']],[web+'a.tsx','<b>창 닫기</b>\n',['diff-tree']],[helper,body.replace('a > b','a < b'),['diff-tree','grep']]]) {
    write(name,content)
    const head = commit()
    assert.deepEqual(calls(base,head),expected,name)
    assert.deepEqual(calls('HEAD^',head),['rev-parse',...expected],name)
    base = head
  }
})

test('a file name cannot forge another change',t => {
  const {root,write,commit} = repository(t)
  write('README.md','a\n')
  const base = commit()
  const name = 'docs/a\ndiff --git b.md'
  write(name,'a\n')
  write('tools/z.sh','exit 1\n')
  const changes = gitChanges(base,commit(),root)
  assert.deepEqual(changes.map(change => change.path),[name,'tools/z.sh'])
  assert.match(changes[1].patch,/exit 1/)
  assert.equal(planQa({changes}).blocked,true)
})
