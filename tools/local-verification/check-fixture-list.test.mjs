import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { copyFileSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { compare, generate } from './check-fixture-list.mjs'
import { listPath } from './qa-scope.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith('GIT_')))
const web = 'app/apps/web/src/'

function repo(t, files) {
  const root = realpathSync(mkdtempSync(join(tmpdir(),'af-fixture-list-')))
  t.after(() => rmSync(root,{recursive:true,force:true}))
  const write = (path, content) => {
    mkdirSync(dirname(join(root,path)),{recursive:true})
    writeFileSync(join(root,path),content)
  }
  const git = (...args) => execFileSync('git',args,{cwd:root,env,encoding:'utf8',stdio:['ignore','pipe','pipe']})
  git('init','-q')
  for (const [path,content] of Object.entries(files)) write(path,content)
  git('add','-A')
  return {root,write,git}
}

test('a production importer is listed and stops propagation', t => {
  const {root} = repo(t,{
    [web+'fixtures/run.json']:'{}\n',
    [web+'mocks/api.ts']:"import run from '../fixtures/run.json'\nexport default run\n",
    [web+'lib/client.ts']:"import api from '../mocks/api'\nexport const client = api\n",
    [web+'app.tsx']:"import { client } from './lib/client'\nexport const app = client\n",
    [web+'shell.tsx']:"import { app } from './app'\nexport const shell = app\n"
  })
  assert.deepEqual(generate(root),[web+'lib/client.ts'])
})

test('propagation continues through test helpers until production code', t => {
  const {root} = repo(t,{
    'app/apps/web/test/fixtures/run.json':'{}\n',
    'app/apps/web/test/helpers/render.ts':"import run from '../fixtures/run.json'\nexport const render = run\n",
    'app/apps/web/test/helpers/index.ts':"export { render } from './render'\n",
    'app/apps/web/test/screen.test.tsx':"import { render } from './helpers'\nrender\n",
    [web+'dev/preview.tsx']:"import { render } from '../../test/helpers'\nexport const preview = render\n",
    [web+'dev/frame.tsx']:"import { preview } from './preview'\nexport const frame = preview\n",
    [web+'plain.ts']:"export const plain = 1\n"
  })
  assert.deepEqual(generate(root),[web+'dev/preview.tsx'])
})

test('the web alias resolves to the web source tree', t => {
  const {root} = repo(t,{
    [web+'mocks/api.ts']:'export const api = 1\n',
    [web+'screens/home.tsx']:"import { api } from '@/mocks/api'\nexport const home = api\n",
    [web+'screens/about.tsx']:"import { home } from '@/screens/home'\nexport const about = home\n"
  })
  assert.deepEqual(generate(root),[web+'screens/home.tsx'])
})

test('workspace package imports resolve without leaking package test files', t => {
  const ui = 'app/packages/ui/'
  const {root} = repo(t,{
    [ui+'package.json']:JSON.stringify({name:'@af/ui'})+'\n',
    [ui+'src/index.ts']:'export const button = 1\n',
    [ui+'src/fixtures/theme.ts']:'export const theme = 1\n',
    [ui+'src/__tests__/index.test.ts']:"import { theme } from '../fixtures/theme'\nimport { button } from '../index'\ntheme\nbutton\n",
    [web+'main.tsx']:"import { button } from '@af/ui'\nexport const main = button\n",
    [web+'theme-view.tsx']:"import { theme } from '@af/ui/fixtures/theme'\nexport const view = theme\n"
  })
  assert.deepEqual(generate(root),[web+'theme-view.tsx'])
})

test('unresolved relative imports and non-literal dynamic imports are listed', t => {
  const {root} = repo(t,{
    [web+'lib/ghost.ts']:"import { gone } from './missing'\nexport const ghost = gone\n",
    [web+'lib/alias-ghost.ts']:"import { gone } from '@/nowhere/gone'\nexport const ghost = gone\n",
    [web+'lib/loader.ts']:'export const load = name => import(name)\n',
    [web+'lib/needs.cjs']:'module.exports = name => require(name)\n',
    [web+'lib/pages.ts']:"export const pages = import.meta.glob('./pages/*.tsx')\n",
    [web+'lib/known.ts']:"import { plain } from './plain'\nimport React from 'react'\nexport const known = [plain,React]\n",
    [web+'lib/plain.ts']:"export const plain = await import('./other')\n",
    [web+'lib/other.ts']:'export const other = 1\n'
  })
  assert.deepEqual(generate(root),[web+'lib/alias-ghost.ts',web+'lib/ghost.ts',web+'lib/loader.ts',web+'lib/needs.cjs',web+'lib/pages.ts'])
})

test('module mock strings and fixture path literals count as fixture use', t => {
  const {root} = repo(t,{
    [web+'fixtures/x.ts']:'export const x = 1\n',
    [web+'mocks/api.ts']:'export const api = 1\n',
    [web+'stub.ts']:"vi.mock('./fixtures/x')\n",
    [web+'lib/shim.ts']:"jest.mock('../mocks/api')\n",
    [web+'lib/paths.ts']:"export const sample = 'assets/fixtures/sample.png'\n",
    [web+'lib/golden.ts']:'export const shot = `shots/goldens/home.png`\n',
    [web+'lib/clean.ts']:"export const sample = 'assets/sample.png'\n"
  })
  assert.deepEqual(generate(root),[web+'lib/golden.ts',web+'lib/paths.ts',web+'lib/shim.ts',web+'stub.ts'])
})

test('native production files that mention fixtures are listed but native tests are not', t => {
  const crate = 'server-rs/crates/af-demo/'
  const {root} = repo(t,{
    [crate+'src/lib.rs']:'mod fixtures;\npub use fixtures::load;\n',
    [crate+'src/fixtures.rs']:'pub fn load() {}\n',
    [crate+'src/plain.rs']:'pub fn plain() {}\n',
    [crate+'tests/load.rs']:'use af_demo::fixtures::load;\n',
    'mobile/android/app/src/main/kotlin/Home.kt':'val path = "testdata/home.json"\n',
    'mobile/android/app/src/test/kotlin/HomeTest.kt':'val path = "fixtures/home.json"\n',
    'tools/mention.rs':'mod fixtures;\n'
  })
  assert.deepEqual(generate(root),[crate+'src/lib.rs','mobile/android/app/src/main/kotlin/Home.kt'].sort())
})

test('reviewed external fixture targets stay listed when fixture use moves to an external test', t => {
  const src = 'server-rs/crates/af-desk-server/src/'
  const conversation = src+'conversation_grounding.rs'
  const decision = src+'decision_grounding.rs'
  const {root} = repo(t,{
    [conversation]:'pub fn verify() {}\n',
    [decision]:'pub fn ground() {}\n',
    [src+'plain.rs']:'pub fn plain() {}\n',
    [src+'tests/moved_corpus.rs']:'const CORPUS: &str = "01-quote-verification.json";\n'
  })
  assert.deepEqual(generate(root),[conversation,decision])
  const partial = repo(t,{
    [decision]:'pub fn ground() {}\n',
    [src+'tests/moved_corpus.rs']:'const CORPUS: &str = "01-quote-verification.json";\n'
  })
  assert.deepEqual(generate(partial.root),[decision])
})

test('open targets of the property mutation registry are listed', t => {
  const src = 'server-rs/crates/af-host/src/'
  const {root} = repo(t,{
    'tools/verify-property-mutations.sh':[
      '#!/bin/sh',
      'host=server-rs/crates/af-host/src',
      'mutation M01 "$host/x.rs" \\',
      '  "a" "b"',
      'mutation M02 "'+src+'y.rs" \\',
      'mutation M03 "$nowhere/z.rs" \\',
      'mutation M04 "'+src+'gone.rs" \\',
      'mutation M05 "server-rs/crates/af-host/tests/w.rs" \\',
      'mutation M06 "server-rs/crates/af-policy/src/rules.rs" \\',
      '  mutation M07 "'+src+'indented.rs" \\',
      ''
    ].join('\n'),
    [src+'x.rs']:'pub fn x() {}\n',
    [src+'y.rs']:'pub fn y() {}\n',
    [src+'z.rs']:'pub fn z() {}\n',
    [src+'indented.rs']:'pub fn i() {}\n',
    'server-rs/crates/af-host/tests/w.rs':'fn w() {}\n',
    'server-rs/crates/af-policy/src/rules.rs':'pub fn r() {}\n'
  })
  assert.deepEqual(generate(root),[src+'x.rs',src+'y.rs'])
})

function drift(t) {
  const made = repo(t,{
    [web+'fixtures/a.json']:'{}\n',
    [web+'b.ts']:"import a from './fixtures/a.json'\nexport const b = a\n",
    [web+'c.ts']:"import a from './fixtures/a.json'\nexport const c = a\n"
  })
  return {...made,b:web+'b.ts',c:web+'c.ts'}
}

test('compare reports every kind of list drift', t => {
  const {root,write,b,c} = drift(t)
  const problems = text => {
    if (text!==null) write(listPath,text)
    return compare(root).problems
  }
  assert.deepEqual(compare(root),{expected:[b,c],problems:['missing-list']})
  assert.deepEqual(problems(b+'\n'+c+'\n'),[])
  assert.deepEqual(problems(b+'\n'),['missing:'+c])
  assert.deepEqual(problems(b+'\n'+c+'\n'+web+'z.ts\n'),['stale:'+web+'z.ts'])
  assert.deepEqual(problems(c+'\n'+b+'\n'),['unsorted-or-duplicate:'+b])
  assert.deepEqual(problems(b+'\n'+b+'\n'+c+'\n'),['unsorted-or-duplicate:'+b])
  assert.deepEqual(problems(b+'\n\n'+c+'\n'),['blank-line:2'])
  assert.deepEqual(problems(b+'\n'+c),['missing-final-newline'])
  assert.deepEqual(problems(''),['missing:'+b,'missing:'+c])
})

test('an empty generated list is written and checked as an empty file', t => {
  const {root,write} = repo(t,{[web+'a.ts']:'export const a = 1\n'})
  write(listPath,'')
  assert.deepEqual(compare(root),{expected:[],problems:[]})
})

test('the command line checks, writes and rejects unknown arguments', t => {
  const {root,b,c} = drift(t)
  const tools = join(root,'tools/local-verification')
  mkdirSync(tools,{recursive:true})
  for (const name of ['check-fixture-list.mjs','qa-scope.mjs']) copyFileSync(join(here,name),join(tools,name))
  const run = (...args) => spawnSync(process.execPath,[join(tools,'check-fixture-list.mjs'),...args],{cwd:root,env,encoding:'utf8'})
  const missing = run('--check')
  assert.equal(missing.status,1)
  assert.match(missing.stderr,/^missing-list$/m)
  const written = run('--write')
  assert.equal(written.status,0)
  assert.deepEqual(JSON.parse(written.stdout),{written:2})
  const clean = run('--check')
  assert.equal(clean.status,0)
  assert.deepEqual(JSON.parse(clean.stdout),{listed:2,problems:0})
  assert.deepEqual(compare(root).expected,[b,c])
  const bare = run()
  assert.equal(bare.status,0)
  writeFileSync(join(root,listPath),b+'\n')
  const stale = run('--check')
  assert.equal(stale.status,1)
  assert.match(stale.stderr,new RegExp('^missing:'+c.replace(/[.]/g,'\\.')+'$','m'))
  const unknown = run('--bogus')
  assert.equal(unknown.status,1)
  assert.equal(unknown.stderr,'expected_check_or_write\n')
})

test('the checked-in fixture-sensitive list is current', () => {
  const root = execFileSync('git',['-C',here,'rev-parse','--show-toplevel'],{env,encoding:'utf8'}).trim()
  assert.deepEqual(compare(root).problems,[])
})
