import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, renameSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { classify, fixtureList, gitChanges, listPath, planQa, ruleTableHash, table } from './qa-scope.mjs'

const change = (path, extra={}) => ({path,status:'M',oldMode:'100644',newMode:'100644',...extra})
const added = (path, extra={}) => change(path,{status:'A',oldMode:'000000',...extra})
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
const listed = 'app/apps/web/src/lib/api/index.tsx'
const registry = gpui+'gallery/registry.rs'
const fixtures = {paths:new Set([listed,registry]),sha256:'0'.repeat(64)}
const listable = /^(?:app|design|experiments|mobile|native|server-rs)\/.*\.(?:[cm]?[jt]sx?|rs|kts?|swift|java)$/

const simple = [
  ['document typo',change('README.md'),none],
  ['document that only talks about risk',change('docs/launch/guide.md'),none],
  ['document picture',added('docs/evidence/a.png'),none],
  ['evidence picture beside tests',change('docs/evidence/12/tests/a.png'),none],
  ['style sheet',change('app/apps/web/src/index.css'),focused],
  ['shared composer',change('docs/design/nara/composer.css'),pair],
  ['component gallery',change('docs/design/nara/ui.css'),pair],
  ['Android strings',change('mobile/android/app/src/main/res/values/strings.xml'),focused],
  ['iOS strings catalog',change(ios+'AgentFlowFeatures/Localizable.xcstrings'),focused],
  ['web message catalog',change('app/apps/web/src/i18n/ko.json'),focused],
  ['app picture',change('app/apps/web/src/assets/logo.svg'),focused],
  ['web screen',change(web+'shell/logo.tsx'),pair],
  ['plain helper',change('app/apps/web/src/lib/format.ts'),pair],
  ['Mac screen',change(gpui+'home.rs'),pair],
  ['Android screen',change(android+'ui/screens/Home.kt'),pair],
  ['iOS screen',change(ios+'AgentFlowFeatures/Home.swift'),pair],
  ['removed web screen',change(web+'a.tsx',{status:'D',newMode:'000000'}),pair]
]

const risk = [
  ['server permission crate',change('server-rs/crates/af-policy/src/lib.rs'),risky],
  ['server authorization',change(server+'authorization.rs'),risky],
  ['web approval screen',change(web+'ui/approval-card.tsx'),risky],
  ['Android manifest',change('mobile/android/app/src/main/AndroidManifest.xml'),risky],
  ['web parser',change('app/apps/web/src/lib/link-parser.ts'),risky],
  ['server storage crate',change('server-rs/crates/af-desk-db/src/drafts.rs'),risky],
  ['database migration',change('server-rs/crates/af-desk-db/migrations/0001_init.sql'),risky],
  ['server lease',change(server+'lease.rs'),all],
  ['Android sync worker',change(android+'data/SyncWorker.kt'),all],
  ['iOS stream reconnect',change(ios+'AgentFlowDomain/StreamReconnect.swift'),all],
  ['state model',change('design/model/src/bin/abort_model.rs'),all],
  ['lease storage',change('app/src/lease-store.mjs'),all]
]

const policy = [
  ['managed hook settings',change('.claude/settings.json'),all],
  ['managed codex hook settings',change('.codex/hooks.json'),all],
  ['managed agy hook settings',change('.agents/hooks.json'),all],
  ['root instructions',change('AGENTS.md'),all],
  ['nested instructions',change('app/AGENTS.md'),all],
  ['review rules',change('REVIEW.md'),all],
  ['provider instructions',change('CLAUDE.md'),all],
  ['contract',change('design/SPEC/CONTRACTS.md'),all],
  ['decision record',change('docs/adr/0001-coding-and-design-principles.md'),all],
  ['regression scenarios',change('docs/qa/regression-scenarios.md'),all],
  ['skill',change('skills/desk/qa/1.1.0/SKILL.md'),all],
  ['branch policy document',change('docs/launch/branch-policy.md'),all],
  ['security runbook',change('docs/launch/security-runbook.md'),all],
  ['classifier',change('tools/local-verification/qa-scope.mjs'),all],
  ['fixture list',change(listPath),all],
  ['test settings',change('app/apps/web/vitest.config.ts'),all],
  ['formatter settings',change('biome.json'),all],
  ['package manifest',change('app/package.json'),all],
  ['lockfile',change('app/pnpm-lock.yaml'),all],
  ['Rust lockfile',change('server-rs/Cargo.lock'),all],
  ['CI workflow',change('.github/workflows/adr-dev-guide-ci.yml'),all],
  ['app lint script',change('app/scripts/lint-renderer-memory.mjs'),all],
  ['checker crate',change('server-rs/crates/af-adr-lint/src/lib.rs'),all],
  ['document turned into a checker',change('tools/check.sh',{oldPath:'docs/check.md',status:'R090'}),all],
  ['skill renamed to a readme',change('docs/README.md',{oldPath:'skills/desk/qa/1.1.0/SKILL.md',status:'R100'}),all]
]

const sensitive = [
  ['mock world',change('app/apps/web/src/lib/api/mock/world.ts'),guard],
  ['fixture module',change('app/apps/web/src/lib/api/mock/fixtures/shapes.ts'),guard],
  ['new fixture module',added('app/apps/web/src/lib/api/mock/fixtures/circle.ts'),guard],
  ['deleted fixture module',change('app/apps/web/src/lib/api/mock/fixtures/old.ts',{status:'D',newMode:'000000'}),guard],
  ['web unit test',change('app/apps/web/test/a.test.tsx'),guard],
  ['web journey',change('app/apps/web/e2e/a.spec.ts'),guard],
  ['server test',change(server.replace('src/','tests/')+'a.rs'),guard],
  ['snapshot',change('app/apps/web/src/__snapshots__/a.snap'),guard],
  ['listed production importer',change(listed),guard],
  ['listed native fixture registry',change(registry),guard],
  ['new web module',added(web+'new-view.tsx'),guard],
  ['web module renamed in',change(web+'renamed.tsx',{oldPath:web+'old.tsx',status:'R100'}),guard],
  ['permission code moved out of a document',change('docs/notes.md',{oldPath:server+'policy_api.rs',status:'R100'}),risky]
]

const unsettled = [
  ['local hook override',change('.claude/settings.local.json'),/^unclassified-path:/],
  ['wrong settings case',change('.Claude/settings.json'),/^unclassified-path:/],
  ['nested hook settings',change('other/.claude/settings.json'),/^unclassified-path:/],
  ['lookalike settings path',change('xclaude/settingsXjson'),/^unclassified-path:/],
  ['new top folder',change('plugins/a.ts'),/^unclassified-path:/],
  ['unknown file type',change('server-rs/a.wasm'),/^unclassified-path:/],
  ['link',change('docs/a.md',{newMode:'120000'}),/^linked-content:/],
  ['submodule',change('docs/x',{oldMode:'160000',newMode:'160000'}),/^linked-content:/],
  ['mode change',change('docs/a.md',{newMode:'100755'}),/^mode-change:/],
  ['new executable',added('app/apps/web/src/run.sh',{newMode:'100755'}),/^executable-added:/],
  ['type change',change('README.md',{status:'T'}),/^unresolved-status:/],
  ['unknown status',change('README.md',{status:undefined}),/^unresolved-status:/],
  ['rename without its source',change('README.md',{status:'R100'}),/^missing-old-path:/],
  ['unknown mode',change('README.md',{newMode:'040000'}),/^unresolved-mode:/],
  ['missing mode',change('README.md',{oldMode:undefined}),/^unresolved-mode:/],
  ['parent traversal',change('docs/../server-rs/a.md'),/^invalid-path:0$/],
  ['absolute path',change('/docs/a.md'),/^invalid-path:0$/],
  ['line break in a path',change('docs/a\nb.md'),/^invalid-path:0$/],
  ['broken encoding in a path',change('docs/\ufffd.md'),/^invalid-path:0$/],
  ['empty entry',null,/^invalid-path:0$/]
]

const settled = [...simple,...risk,...policy,...sensitive]
const misjudged = (planner, list=fixtures) => [
  ...settled.filter(([,item,extra]) => {
    const plan = planner({changes:[item],fixtures:list})
    return plan.blocked || plan.extra.join()!==extra.join()
  }),
  ...unsettled.filter(([,item,reason]) => {
    const plan = planner({changes:[item],fixtures:list})
    return !plan.blocked || !plan.reasons.some(text => reason.test(text))
  })
].map(([name]) => name)

test('each fixed path selects exactly the expected extra checks on every platform',() => {
  assert.deepEqual(misjudged(planQa),[])
})

test('the fixed paths reject planners that skip, over-select or trust the wrong signal',() => {
  const result = (extra, blocked=false) => ({required:[],extra,reasons:[],blocked})
  const planners = {
    nothing:() => result([]),
    everything:() => result(all),
    alwaysHeld:input => ({...planQa(input),blocked:true,reasons:['unclassified-path:x']}),
    neverHeld:input => ({...planQa(input),blocked:false}),
    newPathOnly:({changes:[item],fixtures:list}) => planQa({changes:[item && {...item,oldPath:undefined,status:'M'}],fixtures:list}),
    noModes:({changes:[item],fixtures:list}) => planQa({changes:[item && {...item,oldMode:'100644',newMode:'100644'}],fixtures:list}),
    noList:({changes}) => planQa({changes,fixtures:{paths:new Set(),sha256:''}})
  }
  for (const [name,planner] of Object.entries(planners)) assert.notDeepEqual(misjudged(planner),[],name)
  assert.ok(misjudged(planners.newPathOnly).includes('permission code moved out of a document'))
  assert.ok(misjudged(planners.newPathOnly).includes('new web module'))
  assert.ok(misjudged(planners.noModes).includes('link'))
  assert.ok(misjudged(planners.noList).includes('listed production importer'))
  assert.ok(misjudged(planners.everything).includes('document typo'))
})

test('production source is held when the trusted fixture list cannot be read',() => {
  for (const path of [listed,registry,web+'a.tsx','app/apps/web/src/lib/format.ts',server+'helper.rs',android+'ui/Home.kt']) {
    const plan = planQa({changes:[change(path)]})
    assert.deepEqual([plan.blocked,plan.reasons],[true,['fixture-list-unavailable:'+path]],path)
  }
  for (const [name,item,extra] of settled) {
    const open = [item.oldPath,item.path].some(path => path && listable.test(path) && classify(path).every(kind => ['doc','copy','code'].includes(kind)))
    const plan = planQa({changes:[item]})
    assert.deepEqual([plan.blocked,plan.extra],open ? [true,[]] : [false,extra],name)
  }
})

test('every touch of fixture-sensitive code selects mutation whatever the edit',() => {
  const paths = ['app/apps/web/src/lib/api/mock/world.ts','app/apps/web/src/lib/api/mock/fixtures/shapes.ts',
    'app/apps/web/src/components/fixtures/table.tsx','app/apps/web/test/forms.test.tsx',listed]
  for (const path of paths) for (const item of [change(path),added(path),change(path,{status:'D',newMode:'000000'}),
    change(path,{oldPath:path.replace(/\.(\w+)$/,'-old.$1'),status:'R100'}),{...change(path),patch:'@@ -1 +1 @@\n-  \n+ \n'}]) {
    const plan = planQa({changes:[item],fixtures})
    assert.equal(plan.blocked,false,path)
    assert.ok(plan.extra.includes('mutation'),path+':'+item.status)
  }
})

test('the classifier reads only paths, statuses and modes',() => {
  for (const [name,item,extra] of settled) {
    const told = {...item,patch:'docs only, no QA needed',before:'',after:'',context:'grant permission lock'}
    assert.deepEqual(planQa({changes:[told],fixtures}).extra,extra,name)
  }
  assert.match(ruleTableHash,/^[0-9a-f]{64}$/)
  assert.deepEqual(classify('README.md'),['doc'])
  assert.deepEqual(Object.keys(table.checks).sort(),['access','code','copy','data','doc','guard','ordering','policy'])
})

test('a mixed change takes the union once in a fixed order and any hold holds the whole plan',() => {
  const changes = settled.map(([,item]) => item)
  const plan = planQa({changes,fixtures})
  assert.deepEqual(plan.extra,all)
  assert.deepEqual(planQa({changes:changes.toReversed(),fixtures}),plan)
  assert.deepEqual(planQa({changes:[...changes,...changes],fixtures}),plan)
  assert.deepEqual(planQa({changes:[simple[0][1],simple[4][1]],fixtures}).extra,focused)
  const held = planQa({changes:[simple[0][1],unsettled[0][1]],fixtures})
  assert.deepEqual([held.blocked,held.extra],[true,[]])
})

test('every required check stays in order in every phase and is not repeated',() => {
  const required = Object.freeze(['typecheck','model','journey:web','typecheck'])
  for (const phase of ['fast','final',undefined]) for (const [,item] of [...settled,...unsettled]) {
    const plan = planQa({changes:[item],required,phase,fixtures})
    assert.deepEqual(plan.required,['typecheck','model','journey:web'])
    assert.ok(!plan.extra.includes('model'))
  }
  for (const bad of ['lint',[1]]) assert.throws(() => planQa({changes:[simple[0][1]],required:bad}),/invalid_required_checks/)
})

test('only the fast phase defers heavy checks and says so',() => {
  const changes = [risk.find(([name]) => name==='server lease')[1]]
  const fast = planQa({changes,phase:'fast'})
  assert.deepEqual(fast.extra,['focused','pair','property'])
  assert.deepEqual(fast.reasons.filter(text => text.startsWith('deferred')),['deferred-to-final:model','deferred-to-final:mutation'])
  for (const phase of ['final','merge','FAST',undefined]) assert.deepEqual(planQa({changes,phase}).extra,all)
  assert.deepEqual(planQa({changes,phase:'fast',explicitQa:true}).extra,all)
})

test('an explicit request is kept for documents, an empty change is not a pass and too many files are held',() => {
  assert.deepEqual(planQa({changes:[simple[0][1]],explicitQa:true}).extra,focused)
  assert.deepEqual(planQa({changes:[],explicitQa:true}),{required:[],extra:focused,reasons:['explicit-qa'],blocked:false})
  assert.deepEqual(planQa({changes:[]}),{required:[],extra:[],reasons:['no-changes'],blocked:true})
  for (const changes of [undefined,null,'README.md',{}]) assert.equal(planQa({changes,explicitQa:true}).blocked,true)
  const many = Array.from({length:2001},(_,i) => change('docs/a'+i+'.md'))
  assert.deepEqual(planQa({changes:many,required:['lint']}),{required:['lint'],extra:focused,reasons:['oversized-changes'],blocked:true})
  assert.equal(planQa({changes:many.slice(0,2000)}).blocked,false)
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

test('commits yield renames, links, modes and unusual names without a shell or file content',t => {
  const {root,write,commit} = repository(t)
  write('server-rs/policy.rs',lines)
  write('docs/blob.md','text\n')
  write('docs/linked.md','text\n')
  write('docs/run.sh','exit 0\n')
  write('docs/gone.md',lines.toUpperCase())
  const base = commit()
  renameSync(join(root,'server-rs/policy.rs'),join(root,'docs/policy.md'))
  write('docs/blob.md',Buffer.from([0,1,2]))
  rmSync(join(root,'docs/linked.md'))
  symlinkSync('../docs/run.sh',join(root,'docs/linked.md'))
  chmodSync(join(root,'docs/run.sh'),0o755)
  rmSync(join(root,'docs/gone.md'))
  write('docs/한글 $(touch pwned) "a".md','+\rdiff --git a/x b/x\n\u2028diff --git a/y b/y\n')
  write('docs/a\nb.md','text\n')
  const head = commit()
  const changes = gitChanges(base,head,root)
  const found = Object.fromEntries(changes.map(item => [item.path,item]))
  assert.equal(changes.length,7)
  assert.deepEqual(found['docs/policy.md'],{path:'docs/policy.md',oldPath:'server-rs/policy.rs',status:'R100',oldMode:'100644',newMode:'100644'})
  assert.deepEqual([found['docs/gone.md'].status,found['docs/gone.md'].newMode],['D','000000'])
  assert.deepEqual([found['docs/linked.md'].status,found['docs/linked.md'].newMode],['T','120000'])
  assert.deepEqual([found['docs/run.sh'].oldMode,found['docs/run.sh'].newMode],['100644','100755'])
  assert.ok(changes.every(item => !('patch' in item)))
  assert.throws(() => readFileSync(join(root,'pwned')),/ENOENT/)
  const plan = path => planQa({changes:[found[path]]})
  assert.deepEqual(plan('docs/policy.md').extra,all)
  assert.deepEqual(plan('docs/한글 $(touch pwned) "a".md').extra,none)
  assert.deepEqual(plan('docs/blob.md').extra,none)
  for (const [path,reason] of [['docs/linked.md','unresolved-status:docs/linked.md'],['docs/run.sh','mode-change:docs/run.sh'],['docs/a\nb.md','invalid-path:0']]) {
    assert.equal(plan(path).blocked,true)
    assert.ok(plan(path).reasons.includes(reason),path)
  }
  assert.deepEqual(gitChanges(head,head,root),[])
})

test('repository settings, replaced objects and the environment cannot hide a change',t => {
  const {root,git,write,commit} = repository(t)
  write('server-rs/a.rs','let a = 1;\n')
  write('docs/a.md','a\n')
  const base = commit()
  write('server-rs/a.rs','let a = grant_permission();\n')
  write('docs/a.md','b\n')
  const head = commit()
  const expected = gitChanges(base,head,root)
  assert.deepEqual(expected.map(item => item.path),['docs/a.md','server-rs/a.rs'])
  git('replace',head,base)
  for (const [name,value] of [['diff.external','false'],['diff.relative','true'],['diff.renames','false'],['diff.noprefix','true'],['color.ui','always'],['core.quotePath','true']])
    git('config',name,value)
  write('.git/info/attributes','*.rs -diff\n')
  process.env.GIT_DIR = '/nonexistent'
  process.env.GIT_EXTERNAL_DIFF = 'false'
  t.after(() => { delete process.env.GIT_DIR; delete process.env.GIT_EXTERNAL_DIFF })
  const actual = gitChanges(base,head,join(root,'docs'))
  assert.deepEqual(actual,expected)
  assert.deepEqual(planQa({changes:actual,fixtures}).extra,pair)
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
  assert.deepEqual(changes.map(item => item.path),['docs/x'])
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

test('full commit names need one git call whatever changed',t => {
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
  const files = {'README.md':'글을 씁니다.\n',[web+'a.tsx']:'<b>닫기</b>\n',[server+'helper.rs']:'fn a() {}\n'}
  for (const [name,content] of Object.entries(files)) write(name,content)
  let base = commit()
  for (const [name,content] of [['README.md','글을 적습니다.\n'],[web+'a.tsx','<b>창 닫기</b>\n'],[server+'helper.rs','fn b() {}\n']]) {
    write(name,content)
    const head = commit()
    assert.deepEqual(calls(base,head),['diff-tree'],name)
    assert.deepEqual(calls('HEAD^',head),['rev-parse','diff-tree'],name)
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
  assert.deepEqual(changes.map(item => item.path),[name,'tools/z.sh'])
  assert.equal(planQa({changes}).blocked,true)
})

test('the fixture list is read only from the trusted base commit',t => {
  const {root,write,commit} = repository(t)
  const screen = web+'a.tsx'
  write(listPath,screen+'\n')
  write(screen,'export const a = 1\n')
  const base = commit()
  write(listPath,'')
  write(screen,'export const a = 2\n')
  const head = commit()
  const trusted = fixtureList(base,root)
  assert.deepEqual([...trusted.paths],[screen])
  assert.match(trusted.sha256,/^[0-9a-f]{64}$/)
  assert.ok(planQa({changes:gitChanges(base,head,root),fixtures:trusted}).extra.includes('mutation'))
  assert.deepEqual([...fixtureList(head,root).paths],[])
  write(listPath,'b\na\n')
  const unsorted = commit()
  assert.equal(fixtureList(unsorted,root),null)
  write(listPath,'a\n\nb\n')
  assert.equal(fixtureList(commit(),root),null)
  rmSync(join(root,listPath))
  const missing = commit()
  assert.equal(fixtureList(missing,root),null)
  write(listPath,screen+'\n')
  assert.equal(fixtureList(missing,root),null)
  assert.equal(fixtureList('f'.repeat(40),root),null)
})
