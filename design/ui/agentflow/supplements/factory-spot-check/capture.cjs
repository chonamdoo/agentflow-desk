const { createRequire } = require('node:module')
const { resolve } = require('node:path')
const { pathToFileURL, fileURLToPath } = require('node:url')
const { chromium } = createRequire(resolve(__dirname, '../../../../../app/apps/web/package.json'))('@playwright/test')

async function capture() {
  if (process.platform !== 'darwin') throw new Error('Mac 글꼴로 만든 기준 이미지입니다. macOS에서 실행하세요.')
  const browser = await chromium.launch({ headless: true })
  try {
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1, locale: 'ko-KR', offline: true })
    await page.goto(pathToFileURL(resolve(__dirname, 'index.html')).href)
    const pairs = await page.locator('#states a[href*="screen.html"]').evaluateAll(links => links.map(link => [link.href, link.nextElementSibling.href]))
    for (const [preview, image] of pairs) {
      await page.goto(preview)
      await page.evaluate(() => document.fonts.ready)
      await page.screenshot({ path: fileURLToPath(image), animations: 'disabled', caret: 'hide' })
    }
    const cdp = await page.context().newCDPSession(page)
    await cdp.send('DOM.enable'); await cdp.send('CSS.enable')
    const { root } = await cdp.send('DOM.getDocument')
    const { nodeId } = await cdp.send('DOM.querySelector', { nodeId: root.nodeId, selector: '#item-title' })
    const { fonts } = await cdp.send('CSS.getPlatformFontsForNode', { nodeId })
    console.log(`Chromium ${browser.version()} · ${fonts.map(f => f.postScriptName).join(', ')} · ${pairs.length} PNG`)
  } finally {
    await browser.close()
  }
}
capture().catch(error => { console.error(error); process.exitCode = 1 })
