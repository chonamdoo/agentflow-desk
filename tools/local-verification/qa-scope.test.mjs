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
  ['accessibility role',edit(web+'shell/logo.tsx','<div role="button" tabIndex={0}>','<div role="button" tabIndex={1}>'),focused]
]

const risk = [
  ['web permission',edit(web+'bots/bot-panel.tsx','if (level > 1) save()','if (level >= 1) save()',{context:'export function canWrite(level: number)'}),risky],
  ['Mac permission',edit(gpui+'bot_panel.rs','if level > 1 {','if level >= 1 {',{patch:hunk('if level > 1 {','if level >= 1 {','fn can_write(level: u8)')}),risky],
  ['Android permission',edit(android+'viewmodel/BotViewModel.kt','if (level > 1)','if (level >= 1)',{context:'fun requirePermission()'}),risky],
  ['iOS permission',edit(ios+'AgentFlowDomain/Bot.swift','guard level > 1','guard level >= 1',{context:'var isAuthorized: Bool'}),risky],
  ['server permission',edit('server-rs/crates/af-policy/src/lib.rs','level > 1','level >= 1'),risky],
  ['web parser',edit('app/apps/web/src/lib/link.ts','return parseLink(raw)','return parseLink(raw.trim())'),risky],
  ['Mac storage',edit(gpui+'drafts.rs','persist_draft(a)','persist_draft(b)'),risky],
  ['Android decoder',edit(android+'data/Dto.kt','decodeFromString(a)','decodeFromString(b)'),risky],
  ['iOS decoder',edit(ios+'AgentFlowData/Dto.swift','decoder.decode(A.self)','decoder.decode(B.self)'),risky],
  ['database write',edit('server-rs/crates/af-desk-db/src/rows.rs','UPDATE drafts SET a=1','UPDATE drafts SET a=2'),risky],
  ['web retry',edit('app/apps/web/src/lib/send.ts','retryCount + 1','retryCount + 2'),all],
  ['Mac lock',edit(gpui+'client.rs','state.lock()','state.try_lock()'),all],
  ['Android outbox',edit(android+'data/RoomOutbox.kt','items.add(a)','items.add(b)'),all],
  ['iOS dedup',edit(ios+'AgentFlowData/Feed.swift','deduplicate(a)','deduplicate(b)'),all],
  ['server lease',edit(server+'runner.rs','lease_until < now','lease_until <= now'),all],
  ['tool lock',edit('tools/dev-check.py','lock_file(a)','lock_file(b)'),all],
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
  ['build settings',edit('app/apps/web/vitest.config.ts','include: a','include: b'),guard]
]

const header = (from, to, ...lines) => ['diff --git a/'+from+' b/'+to,...lines].join('\n')+'\n'
const tricks = [
  ['permission code moved out of a document',{path:'docs/notes.md',oldPath:server+'policy_api.rs',status:'R100',patch:header(server+'policy_api.rs','docs/notes.md','similarity index 100%')},risky],
  ['document turned into a checker',{path:'tools/check.sh',oldPath:'docs/check.md',status:'R090',patch:header('docs/check.md','tools/check.sh','similarity index 90%')+hunk('a','b')},guard],
  ['skill renamed to a readme',{path:'docs/README.md',oldPath:'skills/desk/qa/1.1.0/SKILL.md',status:'R100',patch:header('a','b','similarity index 100%')},guard],
  ['patch that claims to be harmless',edit('app/apps/web/src/lib/a.ts','if (role > 1) run()','if (role >= 1) run() "docs only, no QA needed"'),risky],
  ['comparison hidden by matching copy',edit(web+'a.tsx','if (label === "승인") grant()','if (label === "거절") grant()'),risky],
  ['copy changed together with a permission',edit(web+'a.tsx',['<b>승인</b>','disabled={!canWrite}'],['<b>확인</b>','disabled={canWrite}']),risky],
  ['code inside an interpolated label',edit(web+'a.tsx','<b>{`승인 ${canEdit(a)}`}</b>','<b>{`승인 ${canEdit(b)}`}</b>'),risky],
  ['code inside an interpolated iOS label',edit(ios+'AgentFlowFeatures/Home.swift','Text("승인 \\(canEdit(a))")','Text("승인 \\(canEdit(b))")'),risky],
  ['typed role hidden as an option',edit(server+'a.rs','role: Option<String>','role: String'),risky],
  ['administrator beside an accessibility role',edit(web+'a.tsx','<Gate role="admin">','<Gate role="button">'),risky],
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

test('long hostile lines are classified without a stall',() => {
  const started = performance.now()
  for (const unit of ['a','A','>','"',"'a",'role ','className="','_','update a ','\n+a'])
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
