import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { appendFileSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const source=fileURLToPath(new URL('../../',import.meta.url))
const scope='tools/local-verification/qa-scope.mjs', scopeTest='tools/local-verification/qa-scope.test.mjs'
const needed=['tools/local-verification','tools/skill-eval-loop/qa-behavior.mjs','tools/skill-eval-loop/qa-behavior-replay.mjs','skills/skills.lock.json']
const all=['focused','pair','property','mutation','model']
const digest=value=>createHash('sha256').update(value).digest('hex')

function setup(t) {
  const home=realpathSync(mkdtempSync(join(tmpdir(),'af-qa-execute-')))
  t.after(()=>rmSync(home,{recursive:true,force:true,maxRetries:3}))
  const cwd=join(home,'repo'), evidence=join(home,'evidence')
  for (const path of [cwd,evidence]) mkdirSync(path)
  const env={HOME:home,PATH:process.env.PATH,TMPDIR:home}
  const git=(...args)=>execFileSync('git',args,{cwd,env,encoding:'utf8'}).trim()
  const save=()=>{
    git('add','-A')
    git('-c','user.name=Test','-c','user.email=test@example.invalid','commit','-qm','change')
    return git('rev-parse','HEAD')
  }
  const commit=(path,content)=>{
    mkdirSync(dirname(join(cwd,path)),{recursive:true})
    writeFileSync(join(cwd,path),content)
    return save()
  }
  for (const path of needed) cpSync(join(source,path),join(cwd,path),{recursive:true})
  writeFileSync(join(cwd,'README.md'),'first\n')
  git('init','-q')
  const base=save()
  const call=(args,extra={},from=cwd)=>spawnSync(process.execPath,[join(cwd,'tools/local-verification/qa-execute.mjs'),...args],
    {cwd:from,env:{...env,...extra},encoding:'utf8'})
  const args=(head,change={})=>['run',...Object.entries({base,head,evidence,provider:'claude',task:'task-1',...change}).flatMap(([key,value])=>['--'+key,value])]
  const run=(head,change,extra)=>{
    const out=call(args(head,change),extra)
    return {status:out.status,error:out.stderr.trim(),result:out.stdout ? JSON.parse(out.stdout) : null}
  }
  const edit=(path,from,to)=>{
    const text=readFileSync(join(cwd,path),'utf8')
    assert.equal(text.split(from).length,2)
    return commit(path,text.replace(from,()=>to))
  }
  return {home,cwd,evidence,git,commit,edit,base,args,call,run}
}
const probeFolders=evidence=>readdirSync(evidence).filter(name=>/^qa-(?:focused|pair|property|mutation|model)-/.test(name))

test('a receipt change requires the documented check command and all five local probes',t=>{
  const {cwd,commit,run}=setup(t)
  const guide='docs/qa/factory-readiness.md'
  const text=readFileSync(join(source,guide),'utf8')
  const broken=commit(guide,text.replace('git af-verify check "$PR_NUMBER" "$RUN_ID"','git af-verify check "$PR_NUMBER"'))
  const invalid=run(broken)
  assert.deepEqual([invalid.status,invalid.error],[2,'missing_receipt_example'])
  for (const file of ['verify.mjs','integrity.test.mjs']) {
    const path='tools/local-verification/'+file
    appendFileSync(join(cwd,path),'\n')
  }
  const {status,result}=run(commit(guide,text))
  assert.equal(status,0,JSON.stringify(result?.reasons))
  assert.deepEqual(result.coverage,[{target:'receipts',checks:all}])
  assert.deepEqual([result.metrics.started,result.metrics.passed,result.metrics.modelCalls],[5,5,0])
  assert.ok(result.metrics.duplicateProbesSuppressed>0)
  assert.ok(result.metrics.maxOverlap>=2)
  assert.equal(result.authoritative,false)
})

test('a small document change starts no probe and still binds the checkout',t=>{
  const {evidence,commit,run}=setup(t)
  const {status,result}=run(commit('README.md','second\n'))
  assert.equal(status,0)
  assert.deepEqual([result.state,result.authoritative,result.selected,result.metrics.started,result.metrics.executed],['not_needed',false,[],0,0])
  assert.equal(result.requiredChecks.status,'not_executed_here')
  assert.deepEqual(probeFolders(evidence),[])
})

test('selection and coverage share their reads but replay checks the range independently',t=>{
  const {home,commit,run}=setup(t)
  const trace=join(home,'calls')
  const real=execFileSync('/usr/bin/which',['git'],{encoding:'utf8'}).trim()
  writeFileSync(join(home,'git'),'#!/bin/sh\nprintf "%s\\n" "$*" >> "$QA_TRACE"\nexec "$QA_GIT" "$@"\n',{mode:0o755})
  for (const [path,expected,lists] of [['README.md','not_needed',0],['app/src/lease-store.mjs','held',2]]) {
    writeFileSync(trace,'')
    const {result}=run(commit(path,'changed\n'),{},{PATH:home+':'+process.env.PATH,QA_GIT:real,QA_TRACE:trace})
    assert.equal(result.state,expected)
    const calls=readFileSync(trace,'utf8').trim().split('\n')
    assert.equal(calls.filter(line=>line.includes(' --find-renames=')).length,2)
    assert.equal(calls.filter(line=>line.includes(' --no-renames ')).length,1)
    assert.equal(calls.filter(line=>line.includes(' cat-file blob ') && line.endsWith(':tools/local-verification/fixture-sensitive-paths.txt')).length,lists)
    assert.deepEqual([result.metrics.modelCalls,result.metrics.tokens],[0,null])
  }
})

test('a covered risky change runs each selected check once and stores bound evidence',t=>{
  const {cwd,evidence,commit,run,base}=setup(t)
  commit(scope,readFileSync(join(cwd,scope),'utf8')+'\n')
  const head=commit(scopeTest,readFileSync(join(cwd,scopeTest),'utf8')+'\n')
  const {status,result}=run(head)
  assert.equal(status,0,JSON.stringify(result))
  assert.deepEqual([result.state,result.selected,result.targets,result.reasons],['passed',all,['qa-selection'],[]])
  assert.deepEqual([result.metrics.changes,result.metrics.started,result.metrics.passed,result.metrics.missing],[2,5,5,0])
  assert.ok(result.metrics.executed>16)
  assert.equal(probeFolders(evidence).length,5)
  assert.equal(digest(readFileSync(result.evidence.path)),result.evidence.sha256)
  const report=JSON.parse(readFileSync(result.report.path,'utf8'))
  assert.deepEqual([report.binding.base,report.binding.head,report.qa.runId],[base,head,'task-1'])
  for (const {artifact} of report.checks) assert.equal(digest(readFileSync(join(evidence,artifact.path))),artifact.sha256)
  assert.equal(readdirSync(evidence).some(name=>name.startsWith('work-')),false)
})

test('a defect in the selection code fails the probes',t=>{
  const {edit,run}=setup(t)
  const {status,result}=run(edit(scope,'{ blocked = true;','{ blocked = false;'))
  assert.equal(status,1)
  assert.equal(result.state,'held')
  for (const id of ['focused','property','mutation','model']) assert.ok(result.reasons.includes('failed:'+id),id)
})

test('a head that exempts its own selector is held',t=>{
  const {edit,run}=setup(t)
  const {status,result}=run(edit(scope,'policy:order}','policy:[]}'))
  assert.equal(status,1)
  assert.deepEqual([result.state,result.metrics.started],['held',0])
  assert.ok(result.reasons.includes('selector_weakened'))
})

test('a skipped test is not accepted as execution',t=>{
  const {cwd,commit,run}=setup(t)
  const text=readFileSync(join(cwd,scopeTest),'utf8')
  const {status,result}=run(commit(scopeTest,text+"\ntest('later',{skip:true},()=>{})\n"))
  assert.equal(status,1)
  assert.ok(result.reasons.includes('unavailable:focused'))
})

for (const [label,path,reason] of [
  ['product code','app/src/lease-store.mjs','uncovered:model:app/src/lease-store.mjs'],
  ['another verification tool','tools/local-verification/extra.mjs','uncovered:focused:tools/local-verification/extra.mjs'],
  ['an unclassified path','unknown.bin','selection_blocked']
]) test(`missing coverage for ${label} is held without starting a probe`,t=>{
  const {evidence,commit,run}=setup(t)
  const {status,result}=run(commit(path,'export const value = 1\n'))
  assert.equal(status,1)
  assert.equal(result.state,'held')
  const stored=JSON.parse(readFileSync(result.evidence.path,'utf8'))
  assert.ok(stored.reasons.includes(reason),JSON.stringify(stored.reasons))
  assert.deepEqual(probeFolders(evidence),[])
})

test('a dirty checkout, another head and an empty range are held',t=>{
  const {cwd,commit,run,base}=setup(t)
  const head=commit('README.md','second\n')
  assert.deepEqual([run(head,{base:head}).status,run(head,{base:head}).result.reasons.includes('selection_blocked')],[1,true])
  const last=commit('README.md','third\n')
  const other=run(head)
  assert.deepEqual([other.status,other.result.reasons.includes('other_head')],[1,true])
  appendFileSync(join(cwd,'README.md'),'local\n')
  const dirty=run(last,{base})
  assert.deepEqual([dirty.status,dirty.result.state,dirty.result.reasons.includes('dirty_checkout')],[1,'held',true])
})

test('invalid inputs are rejected before anything runs',t=>{
  const {home,cwd,evidence,commit,args,call,run,base}=setup(t)
  const head=commit('README.md','second\n'), marker=join(home,'pwned')
  for (const [change,reason] of [
    [{base:'HEAD~1'},'invalid_commit'],[{head:'0'.repeat(39)},'invalid_commit'],[{provider:'other'},'invalid_provider'],
    [{task:`$(touch ${marker})`},'invalid_task'],[{task:'--run'},'invalid_task'],[{evidence:'evidence'},'invalid_evidence_folder'],
    [{evidence:join(home,'absent')},'missing_evidence_folder'],[{evidence:join(cwd,'tools')},'evidence_inside_checkout'],
    [{base:head,head:base},'base_not_ancestor'],[{base:'a'.repeat(40)},'base_not_ancestor'],[{handlers:marker},'invalid_arguments']
  ]) {
    const out=run(head,change)
    assert.deepEqual([out.status,out.error,out.result],[2,reason,null])
  }
  assert.equal(call([]).status,2)
  assert.equal(call([...args(head).slice(0,-2),'--base',base]).stderr.trim(),'invalid_arguments')
  const outside=join(home,'other')
  mkdirSync(outside)
  execFileSync('git',['init','-q'],{cwd:outside,env:{HOME:home,PATH:process.env.PATH}})
  assert.equal(call(args(head),{},outside).stderr.trim(),'foreign_checkout')
  assert.equal(existsSync(marker),false)
  assert.deepEqual(readdirSync(evidence),[])
})

test('a supported file cannot borrow a missing probe from a different target',t=>{
  const {cwd,commit,run,evidence}=setup(t)
  const sidebar='app/apps/web/test/sidebar-project-group-layout.test.tsx'
  commit(sidebar,'test input')
  const path='tools/local-verification/qa-execute.mjs'
  const text=readFileSync(join(cwd,path),'utf8')
  const restricted=text.replace("checks:['focused','pair','mutation']","checks:['focused','pair']")
  assert.notEqual(text,restricted)
  const {status,result}=run(commit(path,restricted))
  assert.equal(status,1)
  assert.equal(result.state,'held')
  assert.ok(result.reasons.includes('uncovered:mutation:'+sidebar))
  assert.equal(result.metrics.started,0)
  assert.deepEqual(probeFolders(evidence),[])
})

test('importing a probe uses the parser without starting another CLI',t=>{
  const {cwd}=setup(t)
  const file=join(cwd,'tools/local-verification/qa-execute.mjs')
  const out=spawnSync(process.execPath,['--input-type=module','-e',
    "const {pathToFileURL}=await import('node:url'); await import(pathToFileURL(process.argv[1]).href+'?again');",file],
    {cwd,encoding:'utf8'})
  assert.deepEqual([out.status,out.stdout,out.stderr],[0,'',''])
})

function seedWebBase(commit, files = {}) {
  const defaults = {
    'app/apps/web/package.json': JSON.stringify({ name: '@codeden/web', private: true }) + '\n',
    'app/apps/web/test/home-project-request.test.tsx': 'export {}\n',
    'app/apps/web/test/role-chat.test.tsx': 'export {}\n',
    'app/apps/web/test/new-session-conflict.test.tsx': 'export {}\n',
    'app/apps/web/test/other.test.tsx': 'export {}\n',
    'app/apps/web/e2e/home-c20-pm-request.spec.ts': 'export {}\n',
    'app/apps/web/e2e/home-optional-project.spec.ts': 'export {}\n'
  }
  for (const [path, content] of Object.entries({ ...defaults, ...files })) commit(path, content)
  return commit('.gitignore', 'app/apps/web/node_modules/\napp/apps/web/dist/\n')
}

function installFakeWebRuntime(cwd, {
  vitestMode = 'pass',
  playwrightMode = 'pass',
  conflictMode = 'pass',
  viteMode = 'pass'
} = {}) {
  const webRoot = join(cwd, 'app/apps/web')
  const binDir = join(webRoot, 'node_modules/.bin')
  const pwDir = join(webRoot, 'node_modules/@playwright/test')
  const vitestLog = join(binDir, 'vitest.log')
  const playwrightLog = join(binDir, 'playwright.log')
  const viteLog = join(binDir, 'vite.log')
  const pairCounter = join(binDir, 'pair-count.txt')
  mkdirSync(binDir, { recursive: true })
  mkdirSync(pwDir, { recursive: true })
  rmSync(vitestLog, { force: true })
  rmSync(playwrightLog, { force: true })
  rmSync(viteLog, { force: true })
  rmSync(pairCounter, { force: true })
  writeFileSync(join(pwDir, 'package.json'), JSON.stringify({ name: '@playwright/test', main: 'index.cjs' }) + '\n')
  writeFileSync(join(pwDir, 'index.cjs'), `
const fs = require('node:fs')
const { fileURLToPath } = require('node:url')
exports.chromium = {
  async launch() {
    return {
      async newContext() {
        return {
          async newPage() {
            let html = ''
            let searchVal = ''
            let offline = false
            let messageCount = 0
            let draft = ''
            const listeners = []
            const timeoutError = name => Object.assign(new Error('Timeout exceeded: ' + name), { name: 'TimeoutError' })
            const page = {
              on(event, fn) { if (event === 'pageerror') listeners.push(fn) },
              async goto(url) {
                html = fs.readFileSync(fileURLToPath(url.split('?')[0]), 'utf8')
                offline = url.includes('screen=reconnect')
                messageCount = 0
                draft = ''
                if (/\\bPAGE_ERROR\\b/.test(html)) for (const fn of listeners) fn(new Error('page_boom'))
              },
              async close() {},
              frameLocator(sel) { if (sel !== '#stage iframe') throw new Error('frame'); return page },
              locator(sel) {
                if (sel === 'header') return { async isVisible() { return !html.includes('RENDER_BROKEN') } }
                if (sel === '#root > *') return { first() { return { async waitFor() { if (html.includes('RENDER_BROKEN')) throw timeoutError('render') } } } }
                if (sel === '#screen option:checked') return { first() { return { async textContent() { return html.includes('RENDER_BROKEN') ? '' : '홈' } } } }
                if (sel === '#screen option') return { async count() { return html.includes('RENDER_BROKEN') ? 0 : 7 } }
                if (sel === '#featureMap') return {
                  async waitFor() {},
                  async click() {}
                }
                if (sel === '.netline[role="status"]') return { async waitFor() { if (!offline) throw timeoutError('offline') } }
                if (sel === '[data-part="input"] button[aria-label="보내기"]') return {
                  async waitFor() {},
                  async isDisabled() { return offline && !html.includes('OFFLINE_GUARD_BROKEN') },
                  async isEnabled() { return !offline || html.includes('OFFLINE_GUARD_BROKEN') },
                  async click() {
                    if (offline && !html.includes('OFFLINE_GUARD_BROKEN')) throw timeoutError('send-disabled')
                    if (!draft.length || html.includes('RECONNECT_CONTROL_MISSING')) throw timeoutError('send-missing')
                    messageCount++
                    draft = ''
                  }
                }
                if (sel === '.netline button') return {
                  async waitFor() { if (!offline) throw timeoutError('reconnect') },
                  async click() { if (!offline) throw timeoutError('reconnect'); offline = false }
                }
                if (sel === '[data-part="input"] textarea') return {
                  async waitFor() {},
                  async fill(v) { draft = v },
                  async inputValue() { return draft },
                  async press(key) {
                    if (key === 'Enter') {
                      if (!offline || html.includes('OFFLINE_GUARD_BROKEN')) {
                        messageCount++
                        draft = ''
                      } else if (html.includes('OFFLINE_ASYNC_BROKEN')) {
                        setTimeout(() => { messageCount++; draft = '' }, 40)
                      }
                    }
                  }
                }
                if (sel === '[data-part="sent-message"]') return { async count() { return messageCount } }
                if (sel === '#q') return {
                  async waitFor() {},
                  async fill(v) {
                    const prev = searchVal
                    searchVal = v
                    if (v === '예약' && html.includes('SEARCH_INPUT_PAGE_ERROR')) {
                      for (const fn of listeners) fn(new Error('search_input_boom'))
                    }
                    if (prev === '__qa_nonexistent_screen_2257__' && v === '' && html.includes('SEARCH_CLEAR_PAGE_ERROR')) {
                      for (const fn of listeners) fn(new Error('search_clear_boom'))
                    }
                  },
                  async inputValue() { return searchVal }
                }
                if (sel === '#grid article a.btn') return {
                  async count() {
                    if (searchVal === '__qa_nonexistent_screen_2257__') return html.includes('SEARCH_NEGATIVE_BROKEN') ? 1 : 0
                    return 3
                  }
                }
                if (sel === '#count') return {
                  async textContent() {
                    if (searchVal === '__qa_nonexistent_screen_2257__' && !html.includes('SEARCH_NEGATIVE_BROKEN')) return '0개 중 0–0'
                    return '3개 중 1–3'
                  }
                }
                if (sel === '#grid article') return {
                  filter({ hasText }) {
                    return {
                      locator() {
                        return {
                          first() {
                            const hit = hasText === '예약' && searchVal === '예약' && !html.includes('SEARCH_WRONG_MATCH')
                            return {
                              async waitFor() { if (!hit) throw timeoutError('hit') },
                              async isVisible() { return hit },
                              async click() { if (!hit) throw timeoutError('hit') }
                            }
                          }
                        }
                      }
                    }
                  }
                }
                return { async count() { return 0 }, async isVisible() { return false } }
              }
            }
            return page
          }
        }
      },
      async close() {}
    }
  }
}
`)
  const vitestBin = join(binDir, 'vitest')
  writeFileSync(vitestBin, `#!${process.execPath}
const fs = require('node:fs')
const path = require('node:path')
const args = process.argv.slice(2)
if (!args.includes('--retry=0')) process.exit(2)
const outIndex = args.indexOf('--outputFile')
const outFile = args[outIndex + 1]
const tIndex = args.indexOf('-t')
const patternText = tIndex >= 0 ? args[tIndex + 1] : null
const pattern = patternText ? new RegExp(patternText) : null
const isConflict = args.some(a => a.includes('new-session-conflict'))
const mode = isConflict ? ${JSON.stringify(conflictMode)} : ${JSON.stringify(vitestMode)}
const logPath = ${JSON.stringify(vitestLog)}
const counterPath = ${JSON.stringify(pairCounter)}
fs.appendFileSync(logPath, JSON.stringify({
  args,
  pattern: patternText,
  hasSecret: Object.prototype.hasOwnProperty.call(process.env, 'QA_TEST_SECRET')
}) + '\\n')
let pairCall = 0
if (patternText) {
  pairCall = (fs.existsSync(counterPath) ? Number(fs.readFileSync(counterPath, 'utf8')) : 0) + 1
  fs.writeFileSync(counterPath, String(pairCall))
}
if (mode === 'empty_report') {
  fs.writeFileSync(outFile, '')
  process.exit(0)
}
const failThird = mode === 'fail_third_pair_only' && pairCall === 3
const fileMap = isConflict
  ? {
      'test/new-session-conflict.test.tsx': [
        { title: 'starts what the draft says now when Wait is clicked after an edit', status: failThird ? 'failed' : 'passed' },
        { title: "keeps the conflict's derived work key when the text is edited without a typed key", status: 'passed' },
        { title: 'starts nothing from a draft whose text and image were removed', status: mode === 'fail_negative' ? 'failed' : 'passed' },
        { title: 'checks a changed typed work key again instead of deciding', status: 'passed' }
      ]
    }
  : {
      'test/home-project-request.test.tsx': [
        { title: 'posts direct project request and parses delivered response', status: failThird ? 'failed' : 'passed' },
        { title: 'isolates identical questions across two projects', status: 'passed' },
        { title: 'refuses targeted Home send with attachments and preserves draft text and files', status: mode === 'fail_denial' ? 'failed' : 'passed' },
        { title: 'records failedAt timestamp, blocks offline/readonly/403/401 with zero side effects', status: mode === 'skip' ? 'skipped' : 'passed' },
        { title: 'latches readOnlyDenied after 403 forbidden', status: 'passed' }
      ],
      'test/role-chat.test.tsx': [
        { title: "sends a suggestion's text and a pasted image together as the PM's first message", status: 'passed' }
      ]
    }
const requestedFiles = args.filter(a => a.startsWith('test/'))
const selectedFiles = mode === 'missing_role_chat'
  ? requestedFiles.filter(f => f !== 'test/role-chat.test.tsx')
  : requestedFiles
const testResults = selectedFiles.map(rel => {
  const baseRows = (fileMap[rel] ?? []).map(row => {
    const filteredOut = pattern && !pattern.test(row.title)
    const status = filteredOut ? 'pending' : row.status
    const extra = mode === 'retried' && status === 'passed' ? { retryReasons: ['flaky'] } : {}
    return { title: row.title, status, ...extra }
  })
  const hasFail = baseRows.some(r => r.status === 'failed')
  const reportedName = mode === 'wrong_file' ? path.join(process.cwd(), 'test/other.test.tsx') : path.join(process.cwd(), rel)
  return {
    name: reportedName,
    status: mode === 'suite_error' ? 'failed' : hasFail ? 'failed' : 'passed',
    assertionResults: baseRows
  }
})
const allRows = testResults.flatMap(f => f.assertionResults)
const passed = allRows.filter(r => r.status === 'passed').length
const failed = allRows.filter(r => r.status === 'failed').length
const pending = allRows.filter(r => r.status === 'skipped' || r.status === 'pending').length
fs.writeFileSync(outFile, JSON.stringify({
  numTotalTestSuites: testResults.length,
  numPassedTestSuites: mode === 'suite_error' ? 0 : testResults.filter(f => f.status === 'passed').length,
  numFailedTestSuites: mode === 'suite_error' ? 1 : testResults.filter(f => f.status === 'failed').length,
  numPendingTestSuites: 0,
  numTotalTests: allRows.length,
  numPassedTests: mode === 'inconsistent_stats' ? passed + 1 : passed,
  numFailedTests: failed,
  numPendingTests: pending,
  numTodoTests: 0,
  success: failed === 0 && mode !== 'skip',
  testResults
}))
process.exit(mode === 'exit1_all_passed' || failed > 0 ? 1 : 0)
`, { mode: 0o755 })

  const viteBin = join(binDir, 'vite')
  rmSync(viteBin, { force: true })
  if (viteMode !== 'missing_bin') {
    writeFileSync(viteBin, `#!${process.execPath}
const fs = require('node:fs')
const path = require('node:path')
const args = process.argv.slice(2)
if (!args.includes('build')) process.exit(2)
const mode = ${JSON.stringify(viteMode)}
const logPath = ${JSON.stringify(viteLog)}
fs.appendFileSync(logPath, JSON.stringify({
  args,
  cwd: process.cwd(),
  hasSecret: Object.prototype.hasOwnProperty.call(process.env, 'QA_TEST_SECRET')
}) + '\\n')
if (mode === 'fail') process.exit(1)
if (mode === 'pass') {
  const distDir = path.join(process.cwd(), 'dist')
  fs.mkdirSync(distDir, { recursive: true })
  fs.writeFileSync(path.join(distDir, 'index.html'), '<html><body>fresh-build</body></html>\\n')
}
process.exit(0)
`, { mode: 0o755 })
  }

  const playwrightBin = join(binDir, 'playwright')
  writeFileSync(playwrightBin, `#!${process.execPath}
const fs = require('node:fs')
const path = require('node:path')
const args = process.argv.slice(2)
if (!args.includes('--retries=0')) process.exit(2)
const outFile = process.env.PLAYWRIGHT_JSON_OUTPUT_NAME
const mode = ${JSON.stringify(playwrightMode)}
const logPath = ${JSON.stringify(playwrightLog)}
const distIndex = path.join(process.cwd(), 'dist', 'index.html')
fs.appendFileSync(logPath, JSON.stringify({
  args,
  cwd: process.cwd(),
  ci: process.env.CI ?? null,
  hasDist: fs.existsSync(distIndex),
  distContent: fs.existsSync(distIndex) ? fs.readFileSync(distIndex, 'utf8') : null,
  hasSecret: Object.prototype.hasOwnProperty.call(process.env, 'QA_TEST_SECRET')
}) + '\\n')
if (mode === 'empty_report') {
  fs.writeFileSync(outFile, '')
  process.exit(0)
}
const titles = [
  'isolates identical questions across two projects with provenance, evidence link, reload, cross-device sync, readonly 403, revoked 401, and offline retry',
  'resolves same-title ambiguity via server A2UI choice_list option ID, wakes PM once only after confirm, returns generic question to global, and cancels with zero writes'
]
const activeTitles = mode === 'missing_second_e2e' ? titles.slice(0, 1) : titles
const specs = activeTitles.map((title, idx) => {
  const status = mode === 'fail' && idx === 0 ? 'failed' : mode === 'skip' && idx === 0 ? 'skipped' : 'passed'
  const results = mode === 'retried' && idx === 0
    ? [{ status: 'failed', retry: 0 }, { status: 'passed', retry: 1 }]
    : [{ status, retry: 0 }]
  return {
    title,
    file: mode === 'wrong_spec' ? 'home-optional-project.spec.ts' : 'home-c20-pm-request.spec.ts',
    tests: [{ status: status === 'passed' ? 'expected' : status === 'failed' ? 'unexpected' : 'skipped', results }]
  }
})
const passed = specs.filter(s => s.tests[0].results.at(-1).status === 'passed').length
const failed = specs.filter(s => s.tests[0].results.at(-1).status === 'failed').length
const skipped = specs.filter(s => s.tests[0].results.at(-1).status === 'skipped').length
fs.writeFileSync(outFile, JSON.stringify({
  config: { rootDir: mode === 'fixture_root' ? '/tmp/fake-fixtures' : path.join(process.cwd(), 'e2e') },
  errors: mode === 'suite_error' ? [{ message: 'beforeAll crashed' }] : [],
  stats: {
    expected: mode === 'inconsistent_stats' ? passed - 1 : passed,
    unexpected: failed,
    skipped,
    flaky: 0
  },
  suites: [{
    title: mode === 'wrong_spec' ? 'home-optional-project.spec.ts' : 'home-c20-pm-request.spec.ts',
    file: mode === 'wrong_spec' ? 'home-optional-project.spec.ts' : 'home-c20-pm-request.spec.ts',
    specs
  }]
}))
process.exit(mode === 'exit1_all_passed' || failed > 0 ? 1 : 0)
`, { mode: 0o755 })
  return { vitestLog, playwrightLog, viteLog }
}

test('official design assets select the catalog and require the feature and its pair',async()=>{
  const {catalogFiles,planQa}=await import('./qa-scope.mjs')
  const dir='docs/design/nara/'
  const sources=['system/index.js','system/brand.js','design-system.html','Nara-피처맵.html','Nara-설정-비교.html','index.html']
  const assets=new Set(sources)
  for (const file of sources) {
    const text=readFileSync(join(source,dir,file),'utf8')
    for (const [,path] of text.matchAll(/["']((?:[\w-]+\/)*[\w-]+\.(?:js|css|svg|webp|png))["']/g)) assets.add(path)
  }
  const missing=[]
  for (const file of assets) {
    const path=dir+file
    const plan=planQa({changes:[{path,status:'M',oldMode:'100644',newMode:'100644'}]})
    if (!catalogFiles.includes(path)||plan.blocked||!plan.extra.includes('focused')||!plan.extra.includes('pair')) missing.push(path)
    assert.ok(existsSync(join(source,path)),path)
  }
  assert.deepEqual(missing,[])
})

test('catalog changes run the current screens and hold a broken prototype independently of components',async t=>{
  const {cwd,commit,run}=setup(t)
  const dir='docs/design/nara/'
  const path=dir+'Nara-설정-비교.html'
  const callsDir=mkdtempSync(join(tmpdir(),'qa-catalog-calls-'))
  t.after(()=>rmSync(callsDir,{recursive:true,force:true}))
  const callsLog=join(callsDir,'calls.log')
  const checkCallsLog=join(callsDir,'check-calls.log')
  const base=seedWebBase(commit,{
    [dir+'components.html']:'<body>ok</body>',
    [dir+'index.html']:'<body>index</body>',
    [dir+'Nara-피처맵.html']:'<body>map</body>',
    [dir+'check.mjs']:`
      import {appendFileSync} from 'node:fs'
      const argv=process.argv.slice(2)
      appendFileSync('${checkCallsLog}', JSON.stringify(argv)+'\\n')
      if (!['composer','common'].includes(argv[0]) || argv.length !== 1) process.exit(1)
    `,
    'docs/qa/desk-feature-map.md':'| row |',
    [dir+'check-feature-links.mjs']:`
      import {appendFileSync,readFileSync} from 'node:fs'
      const ok=readFileSync('${path}','utf8').includes('working')
      const argv=process.argv.slice(2)
      const [mode,query]=argv
      appendFileSync('${callsLog}', JSON.stringify(argv)+'\\n')
      if (['approvals','onboarding'].includes(mode) ? argv.length!==1 : !['focused','pair'].includes(mode) || !query) process.exit(1)
      const matched=query!=='__qa_missing_map_row__'
      const failures=ok?[]:[{rule:'screens',kind:'empty'}]
      const bad=query==='menus' && readFileSync('${dir}popup-menus.js','utf8').includes('broken')
      console.log(JSON.stringify(mode==='pair' ?
        {matched:Number(matched),targetVisible:matched,errors:0} :
        mode==='approvals' ? {approvalsCases:1,smallSendCases:1,failures} :
        mode==='onboarding' ? {onboardingCases:1,journeys:1,failures} :
        {scope:'focused-screen',fullCheckPassed:false,target:query,selectedRuns:query==='partial'?2:1,executedRuns:bad?0:1,failures}))
    `
  })
  const readCalls = () => existsSync(callsLog) ? readFileSync(callsLog, 'utf8').trim().split('\n').filter(Boolean).map(line => JSON.parse(line)) : []
  const readCheckCalls = () => existsSync(checkCallsLog) ? readFileSync(checkCallsLog, 'utf8').trim().split('\n').filter(Boolean).map(line => JSON.parse(line)) : []
  const resetCalls = () => { rmSync(callsLog, { force: true }); rmSync(checkCallsLog, { force: true }) }
  const actions=()=>readCalls().filter(([mode])=>mode!=='pair')
  const broken=run(commit(path,'<body></body>'),{base,screens:'updates'})
  assert.ok(broken.result,broken.error)
  assert.equal(broken.result.state,'held')
  assert.ok(broken.result.reasons.some(reason=>reason.includes('focused')))
  resetCalls()
  const working=commit(path,'<body>working</body>')
  const missing=run(working,{base})
  assert.equal(missing.result.state,'held')
  assert.deepEqual(readCalls(),[])
  assert.equal(run(working,{base,screens:'updates,'}).status,2)
  const pass=run(working,{base,screens:'updates,updates'})
  assert.deepEqual([pass.result.state,pass.result.targets],['passed',['design-catalog']],JSON.stringify(pass.result.reasons))
  assert.deepEqual(actions(),[['focused','updates']])
  assert.ok(readCalls().some(([mode,query])=>mode==='pair'&&query==='updates'))
  installFakeWebRuntime(cwd)
  resetCalls()
  const script=commit(dir+'composer.js','const composer = true\n')
  const composerRun=run(script,{base:working,screens:'attach'})
  assert.deepEqual([composerRun.result.state,composerRun.result.targets],['passed',['design-catalog']])
  assert.deepEqual(actions(),[['focused','attach']])
  resetCalls()
  const control=commit(dir+'system/components/selection.css','.switch { width: 32px }\n')
  const absent=run(control,{base:script})
  assert.equal(absent.result.state,'held')
  assert.deepEqual(actions(),[])
  const targeted=run(control,{base:script,screens:'updates'})
  assert.deepEqual([targeted.result.state,targeted.result.targets],['passed',['design-catalog']])
  assert.deepEqual(actions(),[['focused','updates']])
  assert.ok(readCalls().some(([mode,query])=>mode==='pair'&&query==='updates'))
  resetCalls()
  const shell=commit(dir+'gallery/phone-shell.js','const shell = true\n')
  const reconnect=run(shell,{base:control,screens:'reconnect'})
  assert.deepEqual([reconnect.result.state,reconnect.result.targets],['passed',['design-catalog','design-preview']])
  assert.ok(reconnect.result.metrics.executed>=8)
  resetCalls()
  const approvalsScript=commit(dir+'thread-approvals.js','const panel = true\n')
  const approvalsRun=run(approvalsScript,{base:shell})
  assert.deepEqual(approvalsRun.result.targets,['design-catalog'])
  assert.ok(approvalsRun.result.reasons.includes('uncovered:property:'+dir+'thread-approvals.js'))
  assert.ok(!approvalsRun.result.reasons.includes('failed:focused'))
  assert.deepEqual(actions(),[['approvals']])
  let onboardingBase=approvalsScript
  for (const [name,...queries] of [['popup-menus','menus'],['gallery-screens','gallery'],['desktop-preview','desktopPreview'],
    ['pm-work-tasks','pmWorkTasks'],['settings-about','aboutVersions','aboutHelp'],['settings-assist','suggestFollowup','readReply'],
    ['settings-fork','forkConfirm'],['settings-limit-access','permissionScope','limitPolicy'],['settings-usage-time','usageTime']]) {
    resetCalls()
    commit(dir+name+'.js','const current = true\n')
    commit(dir+name+'.css','.current { display: block }\n')
    const head=commit(dir+'README.md',name+'\n')
    const {result}=run(head,{base:onboardingBase})
    assert.deepEqual([result.state,result.targets],['passed',['design-catalog']],JSON.stringify([name,result.reasons,actions()]))
    assert.deepEqual(actions(),queries.map(query=>['focused',query]),name)
    onboardingBase=head
  }
  resetCalls()
  const {designCatalogProbes}=await import('./qa-web-probes.mjs')
  const probes=changes=>designCatalogProbes({root:cwd,scratch:callsDir,changes}).focused.run()
  await probes([{path:dir+'desktop-preview.js',oldPath:dir+'popup-menus.js'}])
  assert.deepEqual(actions(),[['focused','desktopPreview'],['focused','menus']])
  resetCalls()
  await assert.rejects(probes([]),/design_scope_missing/)
  assert.deepEqual(actions(),[])
  await assert.rejects(designCatalogProbes({root:cwd,scratch:callsDir,screens:['partial']}).focused.run(),/design_target_incomplete/)
  assert.deepEqual(actions(),[['focused','partial']])
  resetCalls()
  const empty=commit(dir+'popup-menus.js','const broken = true\n')
  assert.equal(run(empty,{base:onboardingBase}).result.state,'held')
  assert.deepEqual(actions(),[['focused','menus']])
  resetCalls()
  commit(dir+'popup-menus.js','const working = true\n')
  const mixed=commit(dir+'index.html','<body>changed index</body>\n')
  assert.equal(run(mixed,{base:empty}).result.state,'held')
  assert.deepEqual(readCalls(),[])
  assert.equal(run(mixed,{base:empty,screens:'updates,menus'}).result.state,'passed')
  assert.deepEqual(actions(),[['focused','updates'],['focused','menus']])
  onboardingBase=mixed
  for (const [file,text,targets=['design-catalog','design-preview']] of [['onboarding.js','const onboarding = true\n',['design-catalog']],['common-parts.js','const parts = true\n'],['common-parts.css','.npg { display: flex }\n'],['icons.js','const icons = true\n']]) {
    resetCalls()
    const head=commit(dir+file,text)
    const {result}=run(head,{base:onboardingBase,screens:'onboarding'})
    assert.deepEqual([result.state,result.targets],['passed',targets])
    assert.deepEqual(actions(),[['onboarding']])
    if (targets.includes('design-preview')) {
      assert.deepEqual(readCheckCalls(), [['common']])
    }
    onboardingBase=head
  }
  resetCalls()
  const style=commit(dir+'composer.css','.voiceComposer { display: grid }\n')
  const shared=run(style,{base:onboardingBase,screens:'listen'})
  assert.deepEqual([shared.result.state,shared.result.targets],['passed',['design-catalog','design-preview']])
  assert.deepEqual(actions(),[['focused','listen']])
  assert.deepEqual(readCheckCalls(), [['composer']])
  for (const kind of ['tokens','spacing']) {
    const token='app/apps/web/src/styles/generated-'+kind+'.css'
    const product=run(commit(token,':root{}\n'),{base:style})
    assert.ok(product.result.reasons.includes('uncovered:focused:'+token))
  }
})

test('design preview runs browser input and negative control probes and fails on defects',t=>{
  const {cwd,evidence,commit,run}=setup(t)
  const setupBase=seedWebBase(commit,{'docs/design/nara/components.html':'<html><body>base</body></html>\n'})
  installFakeWebRuntime(cwd)
  const head=commit('docs/design/nara/components.html','<html><body>ok</body></html>\n')
  const pass=run(head,{base:setupBase})
  assert.equal(pass.status,0,JSON.stringify(pass.result?.reasons))
  assert.deepEqual([pass.result.state,pass.result.selected,pass.result.targets],['passed',['focused','pair'],['design-preview']])
  assert.deepEqual([pass.result.metrics.selected,pass.result.metrics.started,pass.result.metrics.passed,pass.result.metrics.missing],[2,2,2,0])
  assert.ok(pass.result.metrics.executed>=8)
  assert.equal(probeFolders(evidence).length,2)

  const readFocusedResult = runResult => {
    const report = JSON.parse(readFileSync(runResult.report.path, 'utf8'))
    const focused = report.checks.find(item => item.id === 'focused')
    return JSON.parse(readFileSync(join(evidence, focused.artifact.path), 'utf8')).results[0]
  }
  const expectedDesignChecks = { render: 1, search_input: 1, search_negative: 1, offline_negative: 1, reconnect_send: 1 }

  const checker = 'docs/design/nara/check.mjs'
  const brokenChecker = commit(checker, 'throw new Error("checker failed")\n')
  assert.equal(run(brokenChecker,{base:head}).result.state,'held')
  const workingChecker = commit(checker, "if (process.argv.slice(2).join(' ') !== 'pins mirror') process.exit(1)\n")
  assert.equal(run(workingChecker,{base:brokenChecker}).result.state,'passed')

  const brokenOffline=commit('docs/design/nara/components.html','<html><body>OFFLINE_GUARD_BROKEN</body></html>\n')
  const failedOffline=run(brokenOffline,{base:setupBase})
  assert.equal(failedOffline.status,1)
  assert.equal(failedOffline.result.state,'held')
  assert.equal(failedOffline.result.metrics.started,2)
  assert.ok(failedOffline.result.reasons.includes('failed:focused'))
  assert.equal(failedOffline.result.reasons.includes('unavailable:focused'),false)
  const offlineFocused=readFocusedResult(failedOffline.result)
  assert.equal(offlineFocused.verdict,'request-changes')
  assert.deepEqual(offlineFocused.failures,[{rule:'offline_negative',kind:'offline_guard_failed'}])
  assert.deepEqual(offlineFocused.reports.normal.checks,expectedDesignChecks)

  const missingReconnect=commit('docs/design/nara/components.html','<html><body>RECONNECT_CONTROL_MISSING</body></html>\n')
  const failedReconnect=run(missingReconnect,{base:setupBase})
  assert.equal(failedReconnect.status,1)
  assert.equal(failedReconnect.result.state,'held')
  assert.ok(failedReconnect.result.reasons.includes('failed:focused'))
  assert.equal(failedReconnect.result.reasons.includes('unavailable:focused'),false)
  const reconnectFocused=readFocusedResult(failedReconnect.result)
  assert.equal(reconnectFocused.verdict,'request-changes')
  assert.deepEqual(reconnectFocused.failures,[{rule:'reconnect_send',kind:'reconnect_send_failed'}])
  assert.deepEqual(reconnectFocused.reports.normal.checks,expectedDesignChecks)

  const brokenSearch=commit('docs/design/nara/components.html','<html><body>SEARCH_NEGATIVE_BROKEN</body></html>\n')
  const failedSearch=run(brokenSearch,{base:setupBase})
  assert.equal(failedSearch.status,1)
  assert.equal(failedSearch.result.state,'held')
  assert.ok(failedSearch.result.reasons.includes('failed:focused'))
  assert.ok(failedSearch.result.reasons.includes('failed:pair'))

  const restored=commit('docs/design/nara/components.html','<html><body>restored</body></html>\n')
  const repass=run(restored,{base:setupBase})
  assert.equal(repass.status,0,JSON.stringify(repass.result?.reasons))
  assert.equal(repass.result.state,'passed')
})

test('mixed PM composer and unsupported paths run covered probes while staying held and separate selection from execution',t=>{
  const {cwd,evidence,commit,run}=setup(t)
  const setupBase=seedWebBase(commit,{
    'app/apps/web/src/components/orchestration/role-chat.tsx':'export const roleChat = 0\n',
    'app/apps/web/src/components/composer/composer.tsx':'export const composer = 0\n',
    'experiments/desk-gpui/crates/desk-gpui/src/composer.rs':'pub fn composer_old() {}\n',
    'mobile/android/app/src/main/kotlin/com/agentflow/mobile/ui/screens/RoomThreadScreen.kt':'class RoomThreadScreenOld\n'
  })
  installFakeWebRuntime(cwd)
  commit('app/apps/web/src/components/orchestration/role-chat.tsx','export const roleChat = 1\n')
  commit('app/apps/web/src/components/composer/composer.tsx','export const composer = 1\n')
  commit('experiments/desk-gpui/crates/desk-gpui/src/composer.rs','pub fn composer() {}\n')
  const head=commit('mobile/android/app/src/main/kotlin/com/agentflow/mobile/ui/screens/RoomThreadScreen.kt','class RoomThreadScreen\n')
  const {status,result}=run(head,{base:setupBase})
  assert.equal(status,1)
  assert.equal(result.state,'held')
  assert.deepEqual(result.coverage,[{target:'pm-composer',checks:['focused','pair']}])
  assert.deepEqual([result.metrics.selected,result.metrics.started,result.metrics.passed,result.metrics.missing],[4,2,2,2])
  assert.ok(result.metrics.executed>0)
  assert.equal(probeFolders(evidence).length,2)
  const stored=JSON.parse(readFileSync(result.evidence.path,'utf8'))
  assert.ok(stored.reasons.includes('uncovered:focused:mobile/android/app/src/main/kotlin/com/agentflow/mobile/ui/screens/RoomThreadScreen.kt'))
  assert.ok(stored.reasons.includes('uncovered:pair:experiments/desk-gpui/crates/desk-gpui/src/composer.rs'))
  assert.ok(stored.reasons.includes('missing_evidence:property'))
  assert.ok(stored.reasons.includes('missing_evidence:mutation'))

  installFakeWebRuntime(cwd,{vitestMode:'fail_denial'})
  const denialFail=run(head,{base:setupBase})
  assert.equal(denialFail.status,1)
  assert.equal(denialFail.result.state,'held')
  assert.equal(denialFail.result.metrics.failed,2)
  assert.ok(denialFail.result.reasons.includes('failed:focused'))
  assert.ok(denialFail.result.reasons.includes('failed:pair'))

  installFakeWebRuntime(cwd,{playwrightMode:'skip'})
  const skippedE2e=run(head,{base:setupBase})
  assert.equal(skippedE2e.status,1)
  assert.equal(skippedE2e.result.state,'held')
  assert.ok(skippedE2e.result.reasons.includes('unavailable:focused'))
})

test('wrong revision never executes probes or reuses prior SHA results',t=>{
  const {cwd,evidence,commit,run}=setup(t)
  const setupBase=seedWebBase(commit,{'docs/design/nara/components.html':'<html><body>base</body></html>\n'})
  installFakeWebRuntime(cwd)
  const head1=commit('docs/design/nara/components.html','<html><body>v1</body></html>\n')
  commit('README.md','later\n')
  const {status,result}=run(head1,{base:setupBase})
  assert.equal(status,1)
  assert.equal(result.state,'held')
  assert.ok(result.reasons.includes('other_head'))
  assert.deepEqual([result.metrics.selected,result.metrics.started,result.metrics.executed],[2,0,0])
  assert.deepEqual(probeFolders(evidence),[])
})

test('global selector hold still blocks execution even when another path is covered',t=>{
  const {cwd,evidence,commit,run}=setup(t)
  const setupBase=seedWebBase(commit,{'docs/design/nara/components.html':'<html><body>base</body></html>\n'})
  installFakeWebRuntime(cwd)
  commit('docs/design/nara/components.html','<html><body>ok</body></html>\n')
  const head=commit('unknown.bin','raw\n')
  const {status,result}=run(head,{base:setupBase})
  assert.equal(status,1)
  assert.equal(result.state,'held')
  assert.ok(result.reasons.includes('selection_blocked'))
  assert.equal(result.metrics.started,0)
  assert.deepEqual(result.targets,[])
  assert.deepEqual(result.coverage,[])
  assert.deepEqual(probeFolders(evidence),[])
})

test('work-key conflict probe runs in mixed changes while pure unsupported ranges stay honestly held',t=>{
  const {cwd,evidence,commit,run}=setup(t)
  const setupBase=seedWebBase(commit,{
    'server-rs/crates/af-desk-server/src/orchestration/home_binding.rs':'pub fn bind_old() {}\n',
    'app/apps/web/src/components/project/conflict-card.tsx':'export const ConflictCard = 0\n'
  })
  installFakeWebRuntime(cwd)
  const unsupportedOnly=commit('server-rs/crates/af-desk-server/src/orchestration/home_binding.rs','pub fn bind() {}\n')
  const heldOnly=run(unsupportedOnly,{base:setupBase})
  assert.equal(heldOnly.status,1)
  assert.equal(heldOnly.result.state,'held')
  assert.deepEqual([heldOnly.result.metrics.selected,heldOnly.result.metrics.started],[2,0])
  assert.deepEqual(probeFolders(evidence),[])

  const mixed=commit('app/apps/web/src/components/project/conflict-card.tsx','export const ConflictCard = 1\n')
  const mixedRes=run(mixed,{base:setupBase})
  assert.equal(mixedRes.status,1)
  assert.equal(mixedRes.result.state,'held')
  assert.deepEqual(mixedRes.result.coverage,[{target:'work-key-conflict',checks:['focused','pair']}])
  assert.deepEqual([mixedRes.result.metrics.selected,mixedRes.result.metrics.started,mixedRes.result.metrics.passed],[2,2,2])
  assert.ok(mixedRes.result.reasons.includes('uncovered:focused:server-rs/crates/af-desk-server/src/orchestration/home_binding.rs'))
})

test('pair probes execute three independent filtered vitest runs, hide parent secrets, and catch third-run-only failures',t=>{
  const {cwd,commit,run}=setup(t)
  const setupBase=seedWebBase(commit,{
    'app/apps/web/src/components/composer/composer.tsx':'export const composer = 0\n',
    'app/apps/web/src/components/project/conflict-card.tsx':'export const ConflictCard = 0\n'
  })
  const pmHead=commit('app/apps/web/src/components/composer/composer.tsx','export const composer = 1\n')
  const {vitestLog,playwrightLog}=installFakeWebRuntime(cwd)
  const pmPass=run(pmHead,{base:setupBase},{QA_TEST_SECRET:'do-not-leak'})
  assert.equal(pmPass.status,0,JSON.stringify(pmPass.result?.reasons))
  const pmCalls=readFileSync(vitestLog,'utf8').trim().split('\n').map(line=>JSON.parse(line))
  assert.equal(pmCalls.length,4)
  assert.equal(pmCalls[0].pattern,null)
  assert.ok(pmCalls[1].pattern && pmCalls[2].pattern && pmCalls[3].pattern)
  assert.equal(pmCalls[1].pattern,pmCalls[3].pattern)
  assert.notEqual(pmCalls[1].pattern,pmCalls[2].pattern)
  assert.equal(pmCalls.some(call=>call.hasSecret),false)
  const pwCalls=readFileSync(playwrightLog,'utf8').trim().split('\n').map(line=>JSON.parse(line))
  assert.equal(pwCalls.length,1)
  assert.equal(pwCalls[0].hasSecret,false)

  installFakeWebRuntime(cwd,{vitestMode:'fail_third_pair_only'})
  const pmThirdFail=run(pmHead,{base:setupBase})
  assert.equal(pmThirdFail.status,1)
  assert.equal(pmThirdFail.result.state,'held')
  assert.equal(pmThirdFail.result.reasons.includes('failed:focused'),false)
  assert.ok(pmThirdFail.result.reasons.includes('failed:pair'))

  const conflictHead=commit('app/apps/web/src/components/project/conflict-card.tsx','export const ConflictCard = 1\n')
  installFakeWebRuntime(cwd,{conflictMode:'fail_third_pair_only'})
  const conflictThirdFail=run(conflictHead,{base:pmHead})
  assert.equal(conflictThirdFail.status,1)
  assert.equal(conflictThirdFail.result.state,'held')
  assert.equal(conflictThirdFail.result.reasons.includes('failed:focused'),false)
  assert.ok(conflictThirdFail.result.reasons.includes('failed:pair'))
})

test('vitest probe fails closed on exit mismatch, suite errors, empty report, missing coverage, wrong files, retries, and bad stats',t=>{
  const {cwd,commit,run}=setup(t)
  const setupBase=seedWebBase(commit,{'app/apps/web/src/components/composer/composer.tsx':'export const composer = 0\n'})
  const head=commit('app/apps/web/src/components/composer/composer.tsx','export const composer = 1\n')
  for (const vitestMode of ['skip','exit1_all_passed','suite_error','empty_report','missing_role_chat','wrong_file','retried','inconsistent_stats']) {
    installFakeWebRuntime(cwd,{vitestMode})
    const {status,result}=run(head,{base:setupBase})
    assert.equal(status,1,vitestMode)
    assert.equal(result.state,'held',vitestMode)
    assert.ok(result.reasons.includes('unavailable:focused'),`${vitestMode}: ${JSON.stringify(result.reasons)}`)
  }
})

test('playwright probe fails closed on exit mismatch, suite errors, empty report, missing e2e tests, retries, bad stats, wrong spec, and fixtures',t=>{
  const {cwd,commit,run}=setup(t)
  const setupBase=seedWebBase(commit,{'app/apps/web/src/components/composer/composer.tsx':'export const composer = 0\n'})
  const head=commit('app/apps/web/src/components/composer/composer.tsx','export const composer = 1\n')
  for (const playwrightMode of ['exit1_all_passed','suite_error','empty_report','missing_second_e2e','retried','inconsistent_stats','wrong_spec','fixture_root']) {
    installFakeWebRuntime(cwd,{playwrightMode})
    const {status,result}=run(head,{base:setupBase})
    assert.equal(status,1,playwrightMode)
    assert.equal(result.state,'held',playwrightMode)
    assert.ok(result.reasons.includes('unavailable:focused'),`${playwrightMode}: ${JSON.stringify(result.reasons)}`)
  }
})

test('changing only unsupported home-optional-project spec stays uncovered and held without running probes',t=>{
  const {cwd,evidence,commit,run}=setup(t)
  const setupBase=seedWebBase(commit)
  installFakeWebRuntime(cwd)
  const head=commit('app/apps/web/e2e/home-optional-project.spec.ts','export const broken = true\n')
  const {status,result}=run(head,{base:setupBase})
  assert.equal(status,1)
  assert.equal(result.state,'held')
  assert.deepEqual([result.metrics.started,result.metrics.executed],[0,0])
  assert.deepEqual(result.targets,[])
  assert.deepEqual(probeFolders(evidence),[])
  const stored=JSON.parse(readFileSync(result.evidence.path,'utf8'))
  assert.ok(stored.reasons.includes('uncovered:focused:app/apps/web/e2e/home-optional-project.spec.ts'))
  assert.ok(stored.reasons.includes('uncovered:pair:app/apps/web/e2e/home-optional-project.spec.ts'))
})

test('changing catalog test or spec files without mutation coverage holds for independent review',t=>{
  const {cwd,commit,run}=setup(t)
  seedWebBase(commit,{
    'app/apps/web/src/components/composer/composer.tsx':'export const composer = 0\n',
    'app/apps/web/src/components/project/conflict-card.tsx':'export const ConflictCard = 0\n'
  })
  installFakeWebRuntime(cwd)
  for (const testPath of [
    'app/apps/web/test/home-project-request.test.tsx',
    'app/apps/web/test/role-chat.test.tsx',
    'app/apps/web/e2e/home-c20-pm-request.spec.ts',
    'app/apps/web/test/new-session-conflict.test.tsx'
  ]) {
    const before=commit('README.md',`before ${testPath}\n`)
    const head=commit(testPath,`export const weakened = ${JSON.stringify(testPath)}\n`)
    const {status,result}=run(head,{base:before})
    assert.equal(status,1,testPath)
    assert.equal(result.state,'held',testPath)
    assert.equal(result.metrics.started,2,testPath)
    assert.equal(result.metrics.passed,2,testPath)
    assert.ok(result.reasons.includes(`test_changed_needs_review:${testPath}`),`${testPath}: ${JSON.stringify(result.reasons)}`)
  }
  const mixedBase=commit('README.md','mixed base\n')
  commit('app/apps/web/src/components/composer/composer.tsx','export const composer = 1\n')
  const mixedHead=commit('app/apps/web/test/home-project-request.test.tsx','export const weakenedWithProduct = true\n')
  const mixed=run(mixedHead,{base:mixedBase})
  assert.equal(mixed.status,1)
  assert.equal(mixed.result.state,'held')
  assert.ok(mixed.result.reasons.includes('test_changed_needs_review:app/apps/web/test/home-project-request.test.tsx'))
})

test('playwright probe builds fresh isolated dist with CI=1 without touching user dist and fails closed when unavailable',t=>{
  const {cwd,commit,run}=setup(t)
  const setupBase=seedWebBase(commit,{'app/apps/web/src/components/composer/composer.tsx':'export const composer = 0\n'})
  const head=commit('app/apps/web/src/components/composer/composer.tsx','export const composer = 1\n')
  const userDistDir=join(cwd,'app/apps/web/dist')
  const userDistIndex=join(userDistDir,'index.html')
  mkdirSync(userDistDir,{recursive:true})
  writeFileSync(userDistIndex,'<html><body>stale-dist</body></html>\n')
  const {playwrightLog,viteLog}=installFakeWebRuntime(cwd)
  const pass=run(head,{base:setupBase},{QA_TEST_SECRET:'do-not-leak'})
  assert.equal(pass.status,0,JSON.stringify(pass.result?.reasons))
  const realUserWeb=realpathSync(join(cwd,'app/apps/web'))
  const viteCalls=readFileSync(viteLog,'utf8').trim().split('\n').map(line=>JSON.parse(line))
  const pwCalls=readFileSync(playwrightLog,'utf8').trim().split('\n').map(line=>JSON.parse(line))
  assert.equal(viteCalls.length,1)
  assert.equal(pwCalls.length,1)
  assert.notEqual(viteCalls[0].cwd,realUserWeb)
  assert.equal(pwCalls[0].cwd,viteCalls[0].cwd)
  assert.equal(viteCalls[0].hasSecret,false)
  assert.equal(pwCalls[0].ci,'1')
  assert.equal(pwCalls[0].hasDist,true)
  assert.equal(pwCalls[0].distContent,'<html><body>fresh-build</body></html>\n')
  assert.equal(readFileSync(userDistIndex,'utf8'),'<html><body>stale-dist</body></html>\n')

  for (const viteMode of ['missing_bin','fail','missing_dist']) {
    installFakeWebRuntime(cwd,{viteMode})
    const failed=run(head,{base:setupBase})
    assert.equal(failed.status,1,viteMode)
    assert.equal(failed.result.state,'held',viteMode)
    assert.ok(failed.result.reasons.includes('unavailable:focused'),`${viteMode}: ${JSON.stringify(failed.result.reasons)}`)
  }
})

test('design preview catches async offline leak, wrong positive match, and search or clear page errors',t=>{
  const {cwd,evidence,commit,run}=setup(t)
  const setupBase=seedWebBase(commit,{'docs/design/nara/components.html':'<html><body>base</body></html>\n'})
  installFakeWebRuntime(cwd)
  const readFocusedResult=runResult=>{
    const report=JSON.parse(readFileSync(runResult.report.path,'utf8'))
    const focused=report.checks.find(item=>item.id==='focused')
    return JSON.parse(readFileSync(join(evidence,focused.artifact.path),'utf8')).results[0]
  }

  const asyncOffline=commit('docs/design/nara/components.html','<html><body>OFFLINE_ASYNC_BROKEN</body></html>\n')
  const asyncRes=run(asyncOffline,{base:setupBase})
  assert.equal(asyncRes.status,1)
  assert.equal(asyncRes.result.state,'held')
  assert.ok(asyncRes.result.reasons.includes('failed:focused'))
  assert.deepEqual(readFocusedResult(asyncRes.result).failures,[{rule:'offline_negative',kind:'offline_guard_failed'}])

  const wrongMatch=commit('docs/design/nara/components.html','<html><body>SEARCH_WRONG_MATCH</body></html>\n')
  const wrongMatchRes=run(wrongMatch,{base:setupBase})
  assert.equal(wrongMatchRes.status,1)
  assert.equal(wrongMatchRes.result.state,'held')
  assert.ok(wrongMatchRes.result.reasons.includes('failed:pair'))
  assert.ok(wrongMatchRes.result.reasons.includes('failed:focused'))

  const searchInputErr=commit('docs/design/nara/components.html','<html><body>SEARCH_INPUT_PAGE_ERROR</body></html>\n')
  const searchInputRes=run(searchInputErr,{base:setupBase})
  assert.equal(searchInputRes.status,1)
  assert.equal(searchInputRes.result.state,'held')
  assert.ok(searchInputRes.result.reasons.includes('failed:focused'))
  assert.deepEqual(readFocusedResult(searchInputRes.result).failures,[{rule:'search_input',kind:'search_input_failed'}])

  const searchClearErr=commit('docs/design/nara/components.html','<html><body>SEARCH_CLEAR_PAGE_ERROR</body></html>\n')
  const searchClearRes=run(searchClearErr,{base:setupBase})
  assert.equal(searchClearRes.status,1)
  assert.equal(searchClearRes.result.state,'held')
  assert.ok(searchClearRes.result.reasons.includes('failed:focused'))
  assert.deepEqual(readFocusedResult(searchClearRes.result).failures,[{rule:'search_negative',kind:'search_negative_failed'}])
})

test('bounded concurrency and same-turn duplicate suppression work on real product handlers and obey serial and kill-switch overrides',t=>{
  const {cwd,commit,run,call,args}=setup(t)
  const head=commit(scope,readFileSync(join(cwd,scope),'utf8')+'\n')
  const bounded=run(head)
  assert.equal(bounded.status,0,JSON.stringify(bounded.result?.reasons))
  assert.equal(bounded.result.metrics.concurrency,2)
  assert.equal(bounded.result.metrics.maxOverlap,2)
  assert.ok(bounded.result.metrics.overlappedChecks>=2)
  const report=JSON.parse(readFileSync(bounded.result.report.path,'utf8'))
  assert.deepEqual(report.checks.map(item=>item.id),all)

  const serial=run(head,{concurrency:'1'})
  assert.equal(serial.status,0,JSON.stringify(serial.result?.reasons))
  assert.deepEqual([serial.result.metrics.concurrency,serial.result.metrics.maxOverlap,serial.result.metrics.overlappedChecks],[1,1,0])

  const wide=run(head,{concurrency:'4'})
  assert.equal(wide.status,0,JSON.stringify(wide.result?.reasons))
  assert.equal(wide.result.metrics.concurrency,4)
  assert.ok(wide.result.metrics.maxOverlap>=2)

  const disabled=run(head,{},{AFDESK_B_OFF:'1'})
  assert.equal(disabled.status,0,JSON.stringify(disabled.result?.reasons))
  assert.deepEqual([disabled.result.metrics.concurrency,disabled.result.metrics.maxOverlap,disabled.result.metrics.duplicateProbesSuppressed],[1,1,0])

  for (const bad of ['0','5','abc']) {
    const invalid=call([...args(head),'--concurrency',bad])
    assert.deepEqual([invalid.status,invalid.stderr.trim()],[2,'invalid_concurrency'])
  }
})

test('modifying only docs/design/nara/app.js selects design-preview and runs focused and pair probes',t=>{
  const {cwd,evidence,commit,run}=setup(t)
  const setupBase=seedWebBase(commit,{
    'docs/design/nara/components.html':'<html><body>base</body></html>\n',
    'docs/design/nara/app.js':'const state = 0\n',
    'docs/design/nara/check.mjs':`
      import {readFileSync} from 'node:fs'
      import assert from 'node:assert/strict'
      assert.deepEqual(process.argv.slice(2),['pins','mirror'])
      assert.match(readFileSync(new URL('app.js', import.meta.url),'utf8'),/state = 1/)
    `
  })
  installFakeWebRuntime(cwd)
  const head=commit('docs/design/nara/app.js','const state = 1\n')
  const pass=run(head,{base:setupBase})
  assert.equal(pass.status,0,JSON.stringify(pass.result?.reasons))
  assert.deepEqual([pass.result.state,pass.result.selected,pass.result.targets],['passed',['focused','pair'],['design-preview']])
  assert.deepEqual([pass.result.metrics.selected,pass.result.metrics.started,pass.result.metrics.passed,pass.result.metrics.missing],[2,2,2,0])
  assert.ok(pass.result.metrics.executed>=8)
  assert.equal(probeFolders(evidence).length,2)
  const broken=commit('docs/design/nara/app.js','const state = 2\n')
  const held=run(broken,{base:head})
  assert.equal(held.result.state,'held')
  assert.equal(held.result.metrics.passed<2,true)
})
