import { execFile } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, symlinkSync } from 'node:fs'
import { createRequire } from 'node:module'
import { dirname, isAbsolute, join, resolve, sep } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { promisify } from 'node:util'
import { catalogFiles, catalogScreens } from './qa-scope.mjs'

const here = realpathSync(fileURLToPath(import.meta.url))
const execFileAsync = promisify(execFile)
const check = (ok, message) => { if (!ok) throw new Error(message) }
const escapeRegExp = text => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
const buildTestNamePattern = fragments => fragments.map(escapeRegExp).join('|')

const pmRequestUnitTest = 'test/home-project-request.test.tsx'
const roleChatUnitTest = 'test/role-chat.test.tsx'
const pmUnitTests = [pmRequestUnitTest, roleChatUnitTest]
const pmE2eSpec = 'e2e/home-c20-pm-request.spec.ts'
const conflictUnitTest = 'test/new-session-conflict.test.tsx'

const pmAllowedFragments = [
  'posts direct project request and parses delivered response',
  'isolates identical questions across two projects'
]
const pmDeniedFragments = [
  'refuses targeted Home send with attachments and preserves draft text and files',
  'blocks offline/readonly/403/401',
  'latches readOnlyDenied after 403 forbidden'
]
const roleChatRequiredFragments = [
  "sends a suggestion's text and a pasted image together as the PM's first message"
]
const pmE2eRequiredFragments = [
  'isolates identical questions across two projects with provenance, evidence link, reload, cross-device sync, readonly 403, revoked 401, and offline retry',
  'resolves same-title ambiguity via server A2UI choice_list option ID, wakes PM once only after confirm, returns generic question to global, and cancels with zero writes'
]
const conflictValidFragments = [
  'starts what the draft says now when Wait is clicked after an edit',
  "keeps the conflict's derived work key"
]
const conflictInvalidFragments = [
  'starts nothing from a draft whose text and image were removed',
  'checks a changed typed work key again instead of deciding'
]

function resolveWebRoot(root) {
  const webRoot = join(root, 'app/apps/web')
  check(existsSync(webRoot), 'web_root_missing')
  return realpathSync(webRoot)
}

function resolveExpectedWebFile(webRoot, rel, errorCode) {
  check(
    typeof rel === 'string' &&
      rel.length > 0 &&
      !isAbsolute(rel) &&
      !rel.split('/').includes('..'),
    errorCode
  )
  const full = join(webRoot, rel)
  check(existsSync(full), errorCode)
  const real = realpathSync(full)
  check(real.startsWith(webRoot + sep), errorCode)
  return real
}

function resolveReportedPath(webRoot, rawPath, errorCode) {
  check(typeof rawPath === 'string' && rawPath.length > 0, errorCode)
  const candidate = isAbsolute(rawPath) ? rawPath : resolve(webRoot, rawPath)
  check(existsSync(candidate), errorCode)
  const real = realpathSync(candidate)
  check(real.startsWith(webRoot + sep), errorCode)
  return real
}

function resolvePlaywrightFile(webRoot, baseDir, rawFile, expectedSpec, errorCode) {
  check(typeof rawFile === 'string' && rawFile.length > 0, errorCode)
  const candidates = isAbsolute(rawFile)
    ? [rawFile]
    : baseDir
      ? [resolve(baseDir, rawFile)]
      : [resolve(webRoot, rawFile), resolve(webRoot, dirname(expectedSpec), rawFile)]
  for (const candidate of candidates) {
    if (!existsSync(candidate)) continue
    const real = realpathSync(candidate)
    if (real.startsWith(webRoot + sep)) return real
  }
  throw new Error(errorCode)
}

function resolveWebBin(root, name) {
  for (const rel of ['app/apps/web/node_modules/.bin', 'app/node_modules/.bin']) {
    const candidate = join(root, rel, name)
    if (existsSync(candidate)) return candidate
  }
  throw new Error(`${name}_unavailable`)
}

function playwrightEnv(scratch) {
  const env = {
    HOME: scratch,
    TMPDIR: scratch,
    PATH: process.env.PATH,
    LC_ALL: 'C',
    PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD: '1'
  }
  if (process.env.PLAYWRIGHT_BROWSERS_PATH) {
    env.PLAYWRIGHT_BROWSERS_PATH = process.env.PLAYWRIGHT_BROWSERS_PATH
  } else if (process.env.HOME) {
    const cache = join(
      process.env.HOME,
      process.platform === 'darwin' ? 'Library/Caches/ms-playwright' : '.cache/ms-playwright'
    )
    if (existsSync(cache)) env.PLAYWRIGHT_BROWSERS_PATH = cache
  }
  return env
}

function parseJsonReport(reportPath, errorPrefix) {
  check(existsSync(reportPath), `${errorPrefix}_report_missing`)
  const raw = readFileSync(reportPath, 'utf8').trim()
  check(raw.length > 0, `${errorPrefix}_report_empty`)
  let data
  try {
    data = JSON.parse(raw)
  } catch {
    throw new Error(`${errorPrefix}_report_invalid`)
  }
  check(data !== null && typeof data === 'object' && !Array.isArray(data), `${errorPrefix}_report_invalid`)
  return data
}

function parseVitestReport(reportPath, { webRoot, expectedFiles, exitCode, requiredFragments = null, errorPrefix }) {
  const data = parseJsonReport(reportPath, errorPrefix)
  check(Array.isArray(data.testResults) && data.testResults.length > 0, `${errorPrefix}_not_executed`)
  const expectedSet = new Set(expectedFiles)
  const seenFiles = new Set()
  const rows = []
  for (const file of data.testResults) {
    check(file !== null && typeof file === 'object' && !Array.isArray(file), `${errorPrefix}_report_invalid`)
    const resolved = resolveReportedPath(webRoot, file.name, `${errorPrefix}_file_mismatch`)
    check(expectedSet.has(resolved) && !seenFiles.has(resolved), `${errorPrefix}_file_mismatch`)
    seenFiles.add(resolved)
    check(Array.isArray(file.assertionResults) && file.assertionResults.length > 0, `${errorPrefix}_not_executed`)
    check(file.status === 'passed' || file.status === 'failed', `${errorPrefix}_suite_error`)
    const fileHasFailure = file.assertionResults.some(row => row?.status === 'failed')
    check((file.status === 'failed') === fileHasFailure, `${errorPrefix}_suite_error`)
    for (const row of file.assertionResults) {
      check(
        row !== null && typeof row === 'object' && typeof row.title === 'string' && row.title.length > 0,
        `${errorPrefix}_report_invalid`
      )
      check(!(Array.isArray(row.retryReasons) && row.retryReasons.length > 0), `${errorPrefix}_retried`)
      check(row.invocations === undefined || row.invocations === 1, `${errorPrefix}_retried`)
      rows.push({ ...row, file: resolved })
    }
  }
  check(seenFiles.size === expectedSet.size, `${errorPrefix}_file_coverage_missing`)
  check(Number.isInteger(data.numTotalTests) && data.numTotalTests === rows.length && rows.length > 0, `${errorPrefix}_inconsistent`)
  check(typeof data.success === 'boolean', `${errorPrefix}_inconsistent`)
  check((data.numRuntimeErrorTestSuites ?? 0) === 0, `${errorPrefix}_suite_error`)

  const passed = rows.filter(row => row.status === 'passed')
  const failed = rows.filter(row => row.status === 'failed')
  const skipped = rows.filter(row => row.status === 'skipped' || row.status === 'pending')

  check(Number.isInteger(data.numPassedTests) && data.numPassedTests === passed.length, `${errorPrefix}_inconsistent`)
  check(Number.isInteger(data.numFailedTests) && data.numFailedTests === failed.length, `${errorPrefix}_inconsistent`)
  check(Number.isInteger(data.numPendingTests) && data.numPendingTests === skipped.length, `${errorPrefix}_inconsistent`)
  check(Number.isInteger(data.numTodoTests) && data.numTodoTests === 0, `${errorPrefix}_incomplete`)
  check(
    Number.isInteger(data.numFailedTestSuites) && (data.numFailedTestSuites > 0) === (failed.length > 0),
    `${errorPrefix}_suite_error`
  )

  if (requiredFragments === null) {
    check(skipped.length === 0 && passed.length + failed.length === rows.length, `${errorPrefix}_not_executed`)
    check((data.numPendingTestSuites ?? 0) === 0, `${errorPrefix}_incomplete`)
  } else {
    check(passed.length + failed.length + skipped.length === rows.length, `${errorPrefix}_incomplete`)
    const matched = requiredFragments.map(fragment => findAssertion(rows, fragment, `${errorPrefix}_missing_assertion`))
    check(matched.every(row => row.status === 'passed' || row.status === 'failed'), `${errorPrefix}_not_executed`)
    check(
      new Set(matched).size === requiredFragments.length && passed.length + failed.length === requiredFragments.length,
      `${errorPrefix}_filter_mismatch`
    )
  }

  check(data.success === (failed.length === 0), `${errorPrefix}_inconsistent`)
  check((exitCode === 1) === (failed.length > 0), `${errorPrefix}_exit_mismatch`)
  return { rows, passed, failed }
}

function collectPlaywrightSpecs(suites, inheritedFile, out, errorPrefix, onSuiteFile) {
  check(Array.isArray(suites), `${errorPrefix}_report_invalid`)
  for (const suite of suites) {
    check(suite !== null && typeof suite === 'object' && !Array.isArray(suite), `${errorPrefix}_report_invalid`)
    const suiteFile = typeof suite.file === 'string' && suite.file.length > 0 ? suite.file : inheritedFile
    if (typeof suite.file === 'string' && suite.file.length > 0) onSuiteFile(suite.file)
    for (const spec of suite.specs ?? []) {
      check(spec !== null && typeof spec === 'object' && !Array.isArray(spec), `${errorPrefix}_report_invalid`)
      const specFile = typeof spec.file === 'string' && spec.file.length > 0 ? spec.file : suiteFile
      check(Array.isArray(spec.tests) && spec.tests.length > 0, `${errorPrefix}_not_executed`)
      for (const test of spec.tests) {
        check(test !== null && typeof test === 'object' && !Array.isArray(test), `${errorPrefix}_report_invalid`)
        out.push({
          title: spec.title,
          file: specFile,
          testStatus: test.status,
          results: test.results ?? []
        })
      }
    }
    if (suite.suites !== undefined) {
      collectPlaywrightSpecs(suite.suites, suiteFile, out, errorPrefix, onSuiteFile)
    }
  }
  return out
}

function parsePlaywrightReport(reportPath, { webRoot, expectedSpec, expectedAbs, requiredFragments, exitCode, errorPrefix }) {
  const data = parseJsonReport(reportPath, errorPrefix)
  check(!Array.isArray(data.errors) || data.errors.length === 0, `${errorPrefix}_suite_error`)

  let baseDir = null
  if (data.config?.rootDir !== undefined) {
    check(typeof data.config.rootDir === 'string' && data.config.rootDir.length > 0, `${errorPrefix}_spec_mismatch`)
    check(existsSync(data.config.rootDir), `${errorPrefix}_spec_mismatch`)
    const realRootDir = realpathSync(data.config.rootDir)
    check(realRootDir === webRoot || realRootDir.startsWith(webRoot + sep), `${errorPrefix}_spec_mismatch`)
    baseDir = realRootDir
  }

  const verifyFile = rawFile => {
    const resolved = resolvePlaywrightFile(webRoot, baseDir, rawFile, expectedSpec, `${errorPrefix}_spec_mismatch`)
    check(resolved === expectedAbs, `${errorPrefix}_spec_mismatch`)
  }

  const rawCases = []
  collectPlaywrightSpecs(data.suites, null, rawCases, errorPrefix, verifyFile)
  const stats = data.stats
  check(stats !== null && typeof stats === 'object' && !Array.isArray(stats), `${errorPrefix}_inconsistent`)
  check(rawCases.length > 0, `${errorPrefix}_not_executed`)
  check(
    Number.isInteger(stats.expected) &&
      Number.isInteger(stats.unexpected) &&
      Number.isInteger(stats.skipped) &&
      Number.isInteger(stats.flaky),
    `${errorPrefix}_inconsistent`
  )
  check(stats.skipped === 0 && stats.flaky === 0, `${errorPrefix}_incomplete`)

  let passed = 0
  let failed = 0
  const cases = []
  for (const item of rawCases) {
    check(typeof item.title === 'string' && item.title.length > 0, `${errorPrefix}_report_invalid`)
    verifyFile(item.file)
    check(Array.isArray(item.results) && item.results.length === 1, `${errorPrefix}_retried`)
    const first = item.results[0]
    check(first !== null && typeof first === 'object' && !Array.isArray(first), `${errorPrefix}_report_invalid`)
    check(first.retry === undefined || first.retry === 0, `${errorPrefix}_retried`)
    const status = first.status
    check(status === 'passed' || status === 'failed', `${errorPrefix}_incomplete`)
    if (item.testStatus !== undefined) {
      check(item.testStatus === (status === 'passed' ? 'expected' : 'unexpected'), `${errorPrefix}_inconsistent`)
    }
    if (status === 'passed') passed++
    else failed++
    cases.push({ title: item.title, status })
  }
  check(stats.expected === passed && stats.unexpected === failed, `${errorPrefix}_inconsistent`)
  check(passed + failed === cases.length, `${errorPrefix}_inconsistent`)
  check((exitCode === 1) === (failed > 0), `${errorPrefix}_exit_mismatch`)
  for (const fragment of requiredFragments) {
    findAssertion(cases, fragment, `${errorPrefix}_missing_assertion`)
  }
  return { total: cases.length, passed, failed, cases }
}

async function runVitest(root, scratch, tests, signal, errorPrefix, { testNamePattern = null, requiredFragments = null } = {}) {
  const webRoot = resolveWebRoot(root)
  const expectedFiles = tests.map(rel => resolveExpectedWebFile(webRoot, rel, `${errorPrefix}_file_missing`))
  const bin = resolveWebBin(root, 'vitest')
  const report = join(scratch, `${randomUUID()}.json`)
  const args = ['run', ...tests, '--retry=0', '--reporter=json', '--outputFile', report]
  if (testNamePattern !== null) args.push('-t', testNamePattern)
  const options = {
    cwd: webRoot,
    env: { HOME: scratch, TMPDIR: scratch, PATH: process.env.PATH, LC_ALL: 'C' },
    signal,
    timeout: 120_000,
    encoding: 'utf8',
    maxBuffer: 16 * 1024 * 1024
  }
  let exitCode = 0
  try {
    await execFileAsync(bin, args, options)
  } catch (error) {
    if (error.code !== 1) throw error
    exitCode = 1
  }
  return parseVitestReport(report, { webRoot, expectedFiles, exitCode, requiredFragments, errorPrefix })
}

const skipWebEntries = new Set(['dist', 'test-results', 'playwright-report', '.vite'])

function linkDirectoryEntries(srcDir, dstDir, skipNames = new Set()) {
  mkdirSync(dstDir, { recursive: true })
  for (const entry of readdirSync(srcDir)) {
    if (skipNames.has(entry)) continue
    symlinkSync(join(srcDir, entry), join(dstDir, entry))
  }
}

function prepareIsolatedPlaywrightWorkspace(root, scratch) {
  const realRoot = realpathSync(root)
  const webRoot = resolveWebRoot(realRoot)
  const appRoot = join(realRoot, 'app')
  const appsRoot = join(appRoot, 'apps')
  const isolatedRoot = realpathSync(mkdtempSync(join(scratch, 'pw-')))
  for (const topEntry of ['design', 'server-rs']) {
    const src = join(realRoot, topEntry)
    if (existsSync(src)) symlinkSync(src, join(isolatedRoot, topEntry))
  }
  const isolatedApp = join(isolatedRoot, 'app')
  linkDirectoryEntries(appRoot, isolatedApp, new Set(['apps']))
  const isolatedApps = join(isolatedApp, 'apps')
  linkDirectoryEntries(appsRoot, isolatedApps, new Set(['web']))
  const isolatedWeb = join(isolatedApps, 'web')
  mkdirSync(isolatedWeb, { recursive: true })
  for (const entry of readdirSync(webRoot)) {
    if (skipWebEntries.has(entry)) continue
    const src = join(webRoot, entry)
    const dst = join(isolatedWeb, entry)
    if (entry === 'node_modules') symlinkSync(src, dst)
    else cpSync(src, dst, { recursive: true })
  }
  return { isolatedRoot, isolatedWeb }
}

async function runPlaywrightSpec(root, scratch, spec, signal, errorPrefix, { requiredFragments = [] } = {}) {
  const webRoot = resolveWebRoot(root)
  resolveExpectedWebFile(webRoot, spec, `${errorPrefix}_spec_missing`)
  const viteBin = resolveWebBin(root, 'vite')
  const bin = resolveWebBin(root, 'playwright')
  const isolated = prepareIsolatedPlaywrightWorkspace(root, scratch)
  try {
    const isolatedWeb = isolated.isolatedWeb
    const isolatedDist = join(isolatedWeb, 'dist')
    check(!existsSync(isolatedDist), `${errorPrefix}_stale_dist`)
    const expectedAbs = resolveExpectedWebFile(isolatedWeb, spec, `${errorPrefix}_spec_missing`)
    try {
      await execFileAsync(viteBin, ['build'], {
        cwd: isolatedWeb,
        env: { HOME: scratch, TMPDIR: scratch, PATH: process.env.PATH, LC_ALL: 'C' },
        signal,
        timeout: 120_000,
        encoding: 'utf8',
        maxBuffer: 16 * 1024 * 1024
      })
    } catch (error) {
      if (error?.name === 'AbortError') throw error
      throw new Error(`${errorPrefix}_build_failed`)
    }
    check(existsSync(join(isolatedDist, 'index.html')), `${errorPrefix}_dist_missing`)
    check(realpathSync(isolatedDist) === join(isolatedWeb, 'dist'), `${errorPrefix}_dist_mismatch`)
    const report = join(scratch, `${randomUUID()}.json`)
    const options = {
      cwd: isolatedWeb,
      env: { ...playwrightEnv(scratch), CI: '1', PLAYWRIGHT_JSON_OUTPUT_NAME: report },
      signal,
      timeout: 240_000,
      encoding: 'utf8',
      maxBuffer: 32 * 1024 * 1024
    }
    let exitCode = 0
    try {
      await execFileAsync(
        bin,
        ['test', spec, '--reporter=json', '--retries=0', '--workers=1'],
        options
      )
    } catch (error) {
      if (error.code !== 1) throw error
      exitCode = 1
    }
    return parsePlaywrightReport(report, { webRoot: isolatedWeb, expectedSpec: spec, expectedAbs, requiredFragments, exitCode, errorPrefix })
  } finally {
    rmSync(isolated.isolatedRoot, { recursive: true, force: true })
  }
}

function findAssertion(rows, fragment, errorCode) {
  const matched = rows.filter(row => row.title.includes(fragment))
  check(matched.length === 1, errorCode)
  return matched[0]
}

async function runDesignChild(root, scratch, mode, query, signal) {
  const realRoot = realpathSync(root)
  const designFile = join(realRoot, 'docs/design/nara/components.html')
  const webPkg = join(realRoot, 'app/apps/web/package.json')
  check(existsSync(designFile), 'design_file_missing')
  check(existsSync(webPkg), 'web_package_missing')
  const realDesign = realpathSync(designFile)
  const realWebPkg = realpathSync(webPkg)
  check(realDesign.startsWith(realRoot + sep) && realWebPkg.startsWith(realRoot + sep), 'design_path_escape')
  const { stdout } = await execFileAsync(
    process.execPath,
    [here, 'design', mode, realDesign, realWebPkg, query ?? ''],
    {
      cwd: realRoot,
      env: playwrightEnv(scratch),
      signal,
      timeout: 90_000,
      encoding: 'utf8',
      maxBuffer: 8 * 1024 * 1024
    }
  )
  return JSON.parse(stdout)
}

export function designCatalogProbes({ root, scratch, scratchFor, changes = [], screens = [] }) {
  const base = realpathSync(root)
  const folder = join(base, 'docs/design/nara')
  const execution = { mode: 'read-only', isolation: 'per-scratch', locks: [], cancellable: true, dedup: false }
  const targets = new Set(screens)
  let needsScreens = false
  for (const { path, oldPath } of changes) {
    for (const file of [path, oldPath]) {
      const name = /^docs\/design\/nara\/([^/]+)\.(css|js)$/.exec(file)?.[1]
      if (Object.hasOwn(catalogScreens, name)) {
        for (const query of catalogScreens[name]) targets.add(query)
      } else if (file === 'docs/design/nara/onboarding.js') targets.add('onboarding')
      else if (catalogFiles.includes(file)) needsScreens = true
    }
  }
  const aliases = new Map([['menus','menuBot'],['gallery','gallerySwarm'],['approvals','threadApprovals'],['onboarding','onboardTools']])
  const first = targets.values().next().value
  async function run(mode, signal, query = '') {
    check((!needsScreens || screens.length) && targets.size && [...targets].every(target => typeof target === 'string' && target.trim() && target === target.trim()), 'design_scope_missing')
    for (const path of ['check-feature-links.mjs', 'index.html', 'Nara-설정-비교.html', 'Nara-피처맵.html', '../../qa/desk-feature-map.md', '../../../app/apps/web/package.json']) {
      check(realpathSync(join(folder, path)).startsWith(base + sep), 'design_path_escape')
    }
    const temp = scratchFor ? scratchFor('design-catalog-' + mode) : scratch
    const argv = [join(folder, 'check-feature-links.mjs'), mode]
    if (query !== '') argv.push(query)
    const { stdout } = await execFileAsync(process.execPath, argv, {
      cwd: base, env: playwrightEnv(temp), signal, timeout: 360_000
    })
    return JSON.parse(stdout)
  }
  return {
    focused: {
      execution,
      rules: ['screens'],
      timeoutMs: 390_000,
      run: async signal => {
        let executed = 0
        const count = value => Number.isSafeInteger(value) && value > 0
        for (const query of targets) {
          const dedicated = query === 'approvals' || query === 'onboarding'
          const result = dedicated ? await run(query, signal) : await run('focused', signal, query)
          if (query === 'pair') {
            check(result.mode === 'focused-pair' && result.errors === 0 && count(result.routesChecked), 'design_pair_missing')
            executed += result.routesChecked
            continue
          }
          const runs = dedicated ? result[query + 'Cases'] : result.executedRuns
          if (dedicated) {
            check(count(query === 'onboarding' ? result.journeys : result.smallSendCases), 'design_' + query + '_missing')
          } else {
            check(result.scope === 'focused-screen' && result.target === query && result.fullCheckPassed === false, 'design_wrong_target:' + query)
          }
          if (result.selectedRuns !== undefined) {
            check(count(result.selectedRuns) && runs >= result.selectedRuns, 'design_target_incomplete:' + query)
          }
          check(count(runs) && Array.isArray(result.failures) && result.failures.length === 0, 'design_target_missing:' + query)
          executed += runs
        }
        check(executed > 0, 'design_scope_missing')
        return { checks: { screens: executed }, failures: [] }
      }
    },
    pair: {
      execution,
      rule: 'catalog_search',
      timeoutMs: 90_000,
      subjects: { browser: ({ query }, signal) => run('pair', signal, query) },
      positive: { input: { query: aliases.get(first) ?? first }, expected: { matched: 1, targetVisible: true, errors: 0 } },
      negative: { input: { query: '__qa_missing_map_row__' }, expected: { matched: 0, targetVisible: false, errors: 0 } }
    }
  }
}

export function designProbes({ root, scratch, scratchFor, changes = [] }) {
  const focusedScratch = scratchFor ? scratchFor('design-focused') : scratch
  const pairScratch = scratchFor ? scratchFor('design-pair') : scratch
  const checker = 'docs/design/nara/check.mjs'
  const checkChanged = changes.some(({ path, oldPath }) => [path, oldPath].some(file =>
    file === checker || (file?.startsWith('docs/design/nara/') && !catalogFiles.includes(file) &&
      /\.(js|css)$/.test(file) && file !== 'docs/design/nara/parts.js')))
  const composerChanged = changes.some(({ path, oldPath }) => [path, oldPath].includes('docs/design/nara/composer.css'))
  const commonChanged = changes.some(({ path, oldPath }) => [path, oldPath].some(file => /^docs\/design\/nara\/(?:common-parts\.(?:css|js)|icons\.js|parts\.js)$/.test(file)))
  return {
    focused: {
      execution: { mode: 'read-only', isolation: 'per-scratch', locks: [], cancellable: true, dedup: false },
      rules: ['render', 'search_input', 'search_negative', 'offline_negative', 'reconnect_send'],
      timeoutMs: 120_000,
      run: async signal => {
        if (checkChanged || composerChanged || commonChanged) {
          const base = realpathSync(root)
          const script = realpathSync(join(base, checker))
          check(script.startsWith(base + sep), 'design_path_escape')
          const modes = [...(checkChanged ? ['pins', 'mirror'] : []), ...(composerChanged ? ['composer'] : []), ...(commonChanged ? ['common'] : [])]
          await execFileAsync(process.execPath, [script, ...modes], {
            cwd: base, env: playwrightEnv(focusedScratch), signal, timeout: 90_000
          })
        }
        return runDesignChild(root, focusedScratch, 'focused', '', signal)
      }
    },
    pair: {
      execution: { mode: 'read-only', isolation: 'per-scratch', locks: [], cancellable: true, dedup: false },
      rule: 'design_search',
      timeoutMs: 90_000,
      subjects: {
        browser: ({ query }, signal) => runDesignChild(root, pairScratch, 'pair', query, signal)
      },
      positive: {
        input: { query: '예약' },
        expected: { matched: true, targetVisible: true, emptyCount: false, pageErrors: 0 }
      },
      negative: {
        input: { query: '__qa_nonexistent_screen_2257__' },
        expected: { matched: false, targetVisible: false, emptyCount: true, pageErrors: 0 }
      }
    }
  }
}

export function pmComposerProbes({ root, scratch, scratchFor }) {
  const focusedScratch = scratchFor ? scratchFor('pm-focused') : scratch
  const pairScratch = scratchFor ? scratchFor('pm-pair') : scratch
  return {
    focused: {
      execution: { mode: 'read-only', isolation: 'per-scratch', locks: ['web-vitest', 'web-playwright'], cancellable: true, dedup: false },
      rules: ['pm_unit', 'pm_denial_draft', 'pm_e2e'],
      timeoutMs: 300_000,
      run: async signal => {
        const webRoot = resolveWebRoot(root)
        const pmRequestFile = resolveExpectedWebFile(webRoot, pmRequestUnitTest, 'pm_unit_file_missing')
        const roleChatFile = resolveExpectedWebFile(webRoot, roleChatUnitTest, 'pm_unit_file_missing')
        const unit = await runVitest(root, focusedScratch, pmUnitTests, signal, 'pm_unit')
        const pmRequestRows = unit.rows.filter(row => row.file === pmRequestFile)
        const roleChatRows = unit.rows.filter(row => row.file === roleChatFile)
        const deniedRows = pmDeniedFragments.map(fragment => findAssertion(pmRequestRows, fragment, 'missing_pm_assertion'))
        for (const fragment of roleChatRequiredFragments) {
          findAssertion(roleChatRows, fragment, 'missing_role_chat_assertion')
        }
        const e2e = await runPlaywrightSpec(root, focusedScratch, pmE2eSpec, signal, 'pm_e2e', {
          requiredFragments: pmE2eRequiredFragments
        })
        const failures = []
        for (const row of unit.failed) failures.push({ rule: 'pm_unit', kind: 'unit_failed', subject: row.title })
        for (const row of deniedRows) {
          if (row.status !== 'passed') failures.push({ rule: 'pm_denial_draft', kind: 'denial_draft_failed', subject: row.title })
        }
        for (const item of e2e.cases) {
          if (item.status === 'failed') failures.push({ rule: 'pm_e2e', kind: 'e2e_failed', subject: item.title })
        }
        return {
          checks: { pm_unit: unit.rows.length, pm_denial_draft: deniedRows.length, pm_e2e: e2e.total },
          failures
        }
      }
    },
    pair: {
      execution: { mode: 'read-only', isolation: 'per-scratch', locks: ['web-vitest'], cancellable: true, dedup: false },
      rule: 'pm_denial_and_draft',
      timeoutMs: 120_000,
      subjects: {
        pmComposer: async (kind, signal) => {
          check(kind === 'allowed' || kind === 'denied', 'invalid_pm_pair_kind')
          const fragments = kind === 'allowed' ? pmAllowedFragments : pmDeniedFragments
          const unit = await runVitest(root, pairScratch, [pmRequestUnitTest], signal, 'pm_pair', {
            testNamePattern: buildTestNamePattern(fragments),
            requiredFragments: fragments
          })
          const allPassed = fragments.every(
            fragment => findAssertion(unit.rows, fragment, 'missing_pm_assertion').status === 'passed'
          )
          return kind === 'allowed'
            ? { delivered: allPassed, blockedWithDraftKept: false }
            : { delivered: false, blockedWithDraftKept: allPassed }
        }
      },
      positive: { input: 'allowed', expected: { delivered: true, blockedWithDraftKept: false } },
      negative: { input: 'denied', expected: { delivered: false, blockedWithDraftKept: true } }
    }
  }
}

export function conflictProbes({ root, scratch, scratchFor }) {
  const focusedScratch = scratchFor ? scratchFor('conflict-focused') : scratch
  const pairScratch = scratchFor ? scratchFor('conflict-pair') : scratch
  return {
    focused: {
      execution: { mode: 'read-only', isolation: 'per-scratch', locks: ['web-vitest'], cancellable: true, dedup: false },
      rules: ['conflict_unit'],
      timeoutMs: 120_000,
      run: async signal => {
        const unit = await runVitest(root, focusedScratch, [conflictUnitTest], signal, 'conflict_unit')
        for (const fragment of [...conflictValidFragments, ...conflictInvalidFragments]) {
          findAssertion(unit.rows, fragment, 'missing_conflict_assertion')
        }
        return {
          checks: { conflict_unit: unit.rows.length },
          failures: unit.failed.map(row => ({ rule: 'conflict_unit', kind: 'unit_failed', subject: row.title }))
        }
      }
    },
    pair: {
      execution: { mode: 'read-only', isolation: 'per-scratch', locks: ['web-vitest'], cancellable: true, dedup: false },
      rule: 'work_key_conflict',
      timeoutMs: 120_000,
      subjects: {
        conflictCard: async (kind, signal) => {
          check(kind === 'valid_draft' || kind === 'invalid_draft', 'invalid_conflict_pair_kind')
          const fragments = kind === 'valid_draft' ? conflictValidFragments : conflictInvalidFragments
          const unit = await runVitest(root, pairScratch, [conflictUnitTest], signal, 'conflict_pair', {
            testNamePattern: buildTestNamePattern(fragments),
            requiredFragments: fragments
          })
          const allPassed = fragments.every(
            fragment => findAssertion(unit.rows, fragment, 'missing_conflict_assertion').status === 'passed'
          )
          return kind === 'valid_draft'
            ? { resolved: allPassed, blockedInvalid: false }
            : { resolved: false, blockedInvalid: allPassed }
        }
      },
      positive: { input: 'valid_draft', expected: { resolved: true, blockedInvalid: false } },
      negative: { input: 'invalid_draft', expected: { resolved: false, blockedInvalid: true } }
    }
  }
}

const loadTimeoutMs = 10_000
const controlTimeoutMs = 5_000
const offlineSettleMs = 300
const offlinePollIntervalMs = 50
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms))

function isTimeoutError(error) {
  return error?.name === 'TimeoutError'
}

async function waitVisible(locator, timeout = controlTimeoutMs) {
  try {
    await locator.waitFor({ state: 'visible', timeout })
    return true
  } catch (error) {
    if (isTimeoutError(error)) return false
    throw error
  }
}

async function waitAndClick(locator, timeout = controlTimeoutMs) {
  try {
    await locator.waitFor({ state: 'visible', timeout })
    await locator.click({ timeout })
    return true
  } catch (error) {
    if (isTimeoutError(error)) return false
    throw error
  }
}

async function waitAndFill(locator, value, timeout = controlTimeoutMs) {
  try {
    await locator.waitFor({ state: 'visible', timeout })
    await locator.fill(value, { timeout })
    return true
  } catch (error) {
    if (isTimeoutError(error)) return false
    throw error
  }
}

async function pressKey(locator, key, timeout = controlTimeoutMs) {
  try {
    await locator.press(key, { timeout })
    return true
  } catch (error) {
    if (isTimeoutError(error)) return false
    throw error
  }
}

async function readText(locator, timeout = controlTimeoutMs) {
  try {
    return (await locator.textContent({ timeout }))?.trim() ?? ''
  } catch (error) {
    if (isTimeoutError(error)) return ''
    throw error
  }
}

async function readInputValue(locator, timeout = controlTimeoutMs) {
  try {
    return await locator.inputValue({ timeout })
  } catch (error) {
    if (isTimeoutError(error)) return null
    throw error
  }
}

async function readDisabled(locator, timeout = controlTimeoutMs) {
  try {
    return await locator.isDisabled({ timeout })
  } catch (error) {
    if (isTimeoutError(error)) return null
    throw error
  }
}

async function waitUntilEnabled(locator, timeout = controlTimeoutMs) {
  try {
    const deadline = Date.now() + timeout
    while (Date.now() < deadline) {
      if (await locator.isEnabled({ timeout: Math.max(1, deadline - Date.now()) })) return true
      await sleep(offlinePollIntervalMs)
    }
    return false
  } catch (error) {
    if (isTimeoutError(error)) return null
    throw error
  }
}

async function runDesignBrowser(mode, designFile, webPkg, query) {
  const { chromium } = createRequire(webPkg)('@playwright/test')
  check(chromium && typeof chromium.launch === 'function', 'playwright_chromium_unavailable')
  const browser = await chromium.launch({ headless: true })
  const url = pathToFileURL(designFile).href
  try {
    const context = await browser.newContext({ offline: true, viewport: { width: 1280, height: 800 } })
    const page = await context.newPage()
    const conversation = new URL('?platform=web&layout=b&screen=chat', url).href
    const stage = current => current.frameLocator('#stage iframe')
    const results = page.locator('#grid article a.btn')
    const resultFor = value => page.locator('#grid article').filter({ hasText: value }).locator('a.btn').first()
    const emptyResults = async () => (await readText(page.locator('#count'))).startsWith('0개 중 ')
    const pageErrors = []
    const drainPageErrors = () => pageErrors.splice(0).length
    page.on('pageerror', error => pageErrors.push(String(error?.message ?? error)))
    if (mode === 'pair') {
      let matched = false
      let targetVisible = false
      let emptyCount = false
      try {
        await page.goto(conversation, { waitUntil: 'domcontentloaded' })
        await page.locator('#featureMap').waitFor({ state: 'visible', timeout: loadTimeoutMs })
        await page.locator('#featureMap').click({ timeout: controlTimeoutMs })
        await page.locator('#q').waitFor({ state: 'visible', timeout: loadTimeoutMs })
        await page.locator('#q').fill(query, { timeout: controlTimeoutMs })
        matched = (await results.count()) > 0
        targetVisible = await resultFor(query).isVisible()
        emptyCount = await emptyResults()
      } finally {
        await page.close?.()
      }
      return { matched, targetVisible, emptyCount, pageErrors: drainPageErrors() }
    }
    const checks = {
      render: 0,
      search_input: 0,
      search_negative: 0,
      offline_negative: 0,
      reconnect_send: 0
    }
    const failures = []
    const offlineUrl = new URL('?platform=ios&layout=b&screen=reconnect&size=390x844&theme=light', url).href
    let offlineFailed = false
    try {
      await page.goto(conversation, { waitUntil: 'domcontentloaded' })
      await waitVisible(page.locator('#featureMap'), loadTimeoutMs)
      const toolsVisible = await page.locator('header').isVisible()
      const frameVisible = await waitVisible(stage(page).locator('[data-part="input"] textarea'), loadTimeoutMs)
      const heading = await readText(page.locator('#screen option:checked').first())
      const navCount = await page.locator('#screen option').count()
      const renderErrors = drainPageErrors()
      checks.render++
      if (!toolsVisible || !frameVisible || !heading || navCount < 1 || renderErrors > 0) {
        failures.push({ rule: 'render', kind: 'render_failed' })
      }

      const fnTab = page.locator('#featureMap')
      const openedFn = await waitAndClick(fnTab)
      const searchInput = page.locator('#q')
      const searchFilled = openedFn && await waitAndFill(searchInput, '예약')
      const hitBtn = resultFor('예약')
      const hitClicked = searchFilled && await waitAndClick(hitBtn)
      const afterTitle = hitClicked ? await readText(page.locator('#screen option:checked').first()) : ''
      const afterFrame = hitClicked ? await waitVisible(stage(page).locator('#root > *').first(), loadTimeoutMs) : false
      const searchErrors = drainPageErrors()
      checks.search_input++
      if (!openedFn || !searchFilled || !hitClicked || !afterTitle || !afterFrame || searchErrors > 0) {
        failures.push({ rule: 'search_input', kind: 'search_input_failed' })
      }

      const reopenedFn = await waitAndClick(fnTab)
      const negFilled = reopenedFn && await waitAndFill(searchInput, '__qa_nonexistent_screen_2257__')
      const negMatches = negFilled ? await results.count() : -1
      const negEmptyCount = negFilled ? await emptyResults() : false
      const cleared = negFilled && await waitAndFill(searchInput, '')
      const clearedValue = cleared ? await readInputValue(searchInput) : null
      const restoredCount = cleared ? await results.count() : 0
      const negErrors = drainPageErrors()
      checks.search_negative++
      if (!reopenedFn || !negFilled || negMatches !== 0 || !negEmptyCount || !cleared || clearedValue !== '' || restoredCount < 1 || negErrors > 0) {
        failures.push({ rule: 'search_negative', kind: 'search_negative_failed' })
      }

      await page.goto(offlineUrl, { waitUntil: 'domcontentloaded' })
      const offlineFrame = stage(page)
      const sendBtn = offlineFrame.locator('[data-part="input"] button[aria-label="보내기"]')
      const reply = offlineFrame.locator('[data-part="input"] textarea')
      const offlineNote = offlineFrame.locator('.netline[role="status"]')
      const messages = offlineFrame.locator('[data-part="sent-message"]')
      const sendVisible = await waitVisible(sendBtn, loadTimeoutMs)
      const replyVisible = await waitVisible(reply)
      const noteVisible = await waitVisible(offlineNote)
      offlineFailed = !sendVisible || !replyVisible || !noteVisible
      if (!offlineFailed) {
        const initialMessages = await messages.count()
        const disabledOffline = await readDisabled(sendBtn)
        const filledDraft = await waitAndFill(reply, '재연결 테스트')
        const pressed = filledDraft && await pressKey(reply, 'Enter')
        if (disabledOffline !== true || !filledDraft || !pressed || await readDisabled(sendBtn) !== true) {
          offlineFailed = true
        } else {
          const deadline = Date.now() + offlineSettleMs
          while (!offlineFailed) {
            const messagesWhileOffline = await messages.count()
            const draftWhileOffline = await readInputValue(reply)
            if (
              messagesWhileOffline !== initialMessages ||
              typeof draftWhileOffline !== 'string' ||
              !draftWhileOffline.includes('재연결 테스트') ||
              pageErrors.length > 0
            ) {
              offlineFailed = true
              break
            }
            const remaining = deadline - Date.now()
            if (remaining <= 0) break
            await sleep(Math.min(offlinePollIntervalMs, remaining))
          }
        }
      }
    } finally {
      await page.close?.()
    }
    if (drainPageErrors() > 0) {
      offlineFailed = true
    }
    checks.offline_negative++
    if (offlineFailed) {
      failures.push({ rule: 'offline_negative', kind: 'offline_guard_failed' })
    }

    const reconnectPage = await context.newPage()
    const reconnectPageErrors = []
    reconnectPage.on('pageerror', error => reconnectPageErrors.push(String(error?.message ?? error)))
    let reconnectSendVisible = false
    let reconnected = false
    let enabledAfterReconnect = null
    let draftFilled = false
    let messageSent = false
    let messagesAfterSend = 0
    let beforeSendCount = 0
    try {
      await reconnectPage.goto(offlineUrl, { waitUntil: 'domcontentloaded' })
      const reconnectFrame = stage(reconnectPage)
      const reconnectSendBtn = reconnectFrame.locator('[data-part="input"] button[aria-label="보내기"]')
      const reconnectBtn = reconnectFrame.locator('.netline button')
      const reconnectReply = reconnectFrame.locator('[data-part="input"] textarea')
      const reconnectMessages = reconnectFrame.locator('[data-part="sent-message"]')
      reconnectSendVisible = await waitVisible(reconnectSendBtn, loadTimeoutMs)
      beforeSendCount = reconnectSendVisible ? await reconnectMessages.count() : 0
      draftFilled = reconnectSendVisible && await waitAndFill(reconnectReply, '재연결 테스트')
      reconnected = draftFilled && await waitAndClick(reconnectBtn)
      enabledAfterReconnect = reconnected ? await waitUntilEnabled(reconnectSendBtn) : null
      const preserved = enabledAfterReconnect && await readInputValue(reconnectReply) === '재연결 테스트'
      messageSent = preserved && await reconnectMessages.count() === beforeSendCount && await waitAndClick(reconnectSendBtn)
      if (messageSent) {
        const deadline = Date.now() + controlTimeoutMs
        while (Date.now() < deadline) {
          messagesAfterSend = await reconnectMessages.count()
          if (messagesAfterSend === beforeSendCount + 1) break
          await sleep(offlinePollIntervalMs)
        }
      }
    } finally {
      await reconnectPage.close?.()
    }
    checks.reconnect_send++
    if (
      !reconnectSendVisible ||
      !reconnected ||
      enabledAfterReconnect !== true ||
      !draftFilled ||
      !messageSent ||
      messagesAfterSend !== beforeSendCount + 1 ||
      reconnectPageErrors.length > 0
    ) {
      failures.push({ rule: 'reconnect_send', kind: 'reconnect_send_failed' })
    }

    return { checks, failures }
  } finally {
    await browser.close()
  }
}

if (process.argv[1] && realpathSync(process.argv[1]) === here) {
  const [command, mode, designFile, webPkg, query] = process.argv.slice(2)
  check(command === 'design' && (mode === 'focused' || mode === 'pair'), 'invalid_probe_command')
  const output = await runDesignBrowser(mode, designFile, webPkg, query ?? '')
  console.log(JSON.stringify(output))
}
