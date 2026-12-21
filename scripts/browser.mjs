import assert from 'node:assert/strict';
import { chromium } from '../target/browser/node_modules/playwright-core/index.mjs';

const browser = await chromium.launch({
  channel: process.platform === 'win32' ? 'msedge' : 'chrome',
  args: ['--enable-unsafe-webgpu', '--use-angle=swiftshader', '--enable-unsafe-swiftshader']
});
try {
  const page = await browser.newPage();
  page.on('pageerror', console.error);
  page.on('console', msg => console.log(msg.text()));
  // Observe the real worker responses, including the incremental file picker.
  await page.addInitScript(() => {
    window.replies = [];
    window.Worker = class extends Worker {
      constructor(...args) {
        super(...args);
        this.addEventListener('message', ({ data }) => {
          const bytes = new Uint8Array(data);
          window.replies.push({ size: bytes.length, text: new TextDecoder().decode(bytes.slice(0, 150)) });
        });
      }
    };
  });
  await page.goto(process.env.SIGMUND_TEST_URL || 'http://127.0.0.1:8080/');
  // The viewer removes the loading indicator only after eframe starts.
  await page.locator('#scope').waitFor();
  await page.locator('#loading').waitFor({state: 'detached'});
  await page.waitForFunction(() => replies.some(r => r.size > 32768));
  await page.locator('#scope').focus();
  const discovery = page.waitForResponse(r => r.url().endsWith('/api/v2/analysis'));
  await page.keyboard.press('o');
  assert.equal((await discovery).status(), 200);
  let posts = 0;
  page.on('request', req => { if (req.method() === 'POST') posts++; });
  await page.evaluate(() => { replies.length = 0; });
  const files = page.locator('#files');
  await files.setInputFiles({ name: 'local.sigmf-data', mimeType: 'application/octet-stream',
    buffer: Buffer.alloc(65536, Buffer.from([64,0,0,64,192,0,0,192])) });
  await page.waitForFunction(() => replies.some(r => r.text.includes('local.sigmf-meta')));
  await files.setInputFiles({ name: 'local.sigmf-meta', mimeType: 'application/json',
    buffer: Buffer.from(JSON.stringify({
      global: {'core:version':'1.2.6', 'core:datatype':'ci8', 'core:sample_rate':1e6},
      captures: [{'core:sample_start':0}], annotations: []
    })) });
  await page.waitForFunction(() => {
    const opened = replies.findIndex(r => r.text.includes('local.sigmf-data'));
    return opened >= 0 && replies.slice(opened + 1).some(r => r.size > 32768);
  });
  assert.equal(posts, 0, 'browser local analysis must not send files or analysis requests');
} finally {
  await browser.close();
}
