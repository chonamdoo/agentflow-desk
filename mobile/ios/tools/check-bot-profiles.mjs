import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'

const usage = 'After #2123 merges, install app web dependencies and its Playwright Chromium. Run node mobile/ios/tools/check-bot-profiles.mjs from the repository root.'
if (process.argv.includes('--help')) {
  console.log(usage)
  process.exit(0)
}

const source = new URL('../../../design/ui/agentflow/assets/profiles/', import.meta.url)
const assets = new URL('../AgentFlowApp/Assets.xcassets/BotProfiles.imageset/', import.meta.url)
const json = url => JSON.parse(readFileSync(url, 'utf8'))
const sha256 = data => createHash('sha256').update(data).digest('hex')
const names = json(new URL('names.json', source))
assert.equal(names.length, 16)
const { images } = json(new URL('Contents.json', assets))
assert.equal(images.length, 2)

const fromWeb = createRequire(new URL('../../../app/apps/web/package.json', import.meta.url))
const { chromium } = fromWeb(process.env.PLAYWRIGHT_CORE_PATH || '@playwright/test')
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_EXECUTABLE_PATH })
try {
  const page = await browser.newPage({ viewport: { width: 304, height: 304 }, deviceScaleFactor: 3 })
  await page.route(/^https?:/, route => route.abort())
  for (const suffix of ['', '-dark']) {
    const filename = 'BotProfiles' + suffix + '.png'
    const image = images.find(entry => entry.filename === filename)
    assert.equal(image?.scale, '1x')
    assert.deepEqual(image.appearances ?? [], suffix ? [{ appearance: 'luminosity', value: 'dark' }] : [])
    const png = readFileSync(new URL(filename, assets))
    assert.equal(png.readUInt32BE(16), 912)
    assert.equal(png.readUInt32BE(20), 912)
    const tiles = names.map((name, index) => {
      const file = 'preset-' + index + suffix + '.svg'
      const svg = readFileSync(new URL(file, source))
      console.log(file, name, 'x=' + (index % 4) * 228, 'y=' + Math.floor(index / 4) * 228, sha256(svg))
      return '<img width="76" height="76" src="data:image/svg+xml;base64,' + svg.toString('base64') + '">'
    })
    await page.setContent('<style>body{margin:0;display:grid;grid-template-columns:repeat(4,76px)}</style>' + tiles.join(''))
    await page.evaluate(() => Promise.all(Array.from(document.images, image => image.decode())))
    const rendered = await page.screenshot({ omitBackground: true })
    console.log(filename, '912x912', 'stored=' + sha256(png), 'rendered=' + sha256(rendered))
    assert.equal(sha256(png), sha256(rendered), filename + ' does not match the 16 source SVGs')
  }
} finally {
  await browser.close()
}
