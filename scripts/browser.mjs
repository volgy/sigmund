import assert from 'node:assert/strict';
import { chromium } from '../target/browser/node_modules/playwright-core/index.mjs';

const browser = await chromium.launch({
  channel: process.platform === 'win32' ? 'msedge' : 'chrome',
  args: ['--enable-unsafe-webgpu', '--use-angle=swiftshader', '--enable-unsafe-swiftshader']
});
try {
  const page = await browser.newPage();
  const standalone = process.argv.includes('--standalone');
  let posts = 0;
  page.on('request', req => { if (req.method() === 'POST') posts++; });
  page.on('pageerror', console.error);
  page.on('console', msg => console.log(msg.text()));
  // Observe the real worker responses, including the incremental file picker.
  await page.addInitScript(() => {
    window.replies = [];
    window.workers = 0;
    window.Worker = class extends Worker {
      constructor(...args) {
        super(...args);
        window.workers++;
        this.addEventListener('message', ({ data }) => {
          const bytes = new Uint8Array(data);
          window.replies.push({
            worker: this, size: bytes.length, text: new TextDecoder().decode(bytes.slice(0, 150))
          });
        });
      }
    };
  });
  await page.goto(process.env.SIGMUND_TEST_URL || 'http://127.0.0.1:8080/');
  await page.locator('link[rel="icon"]').evaluate(async link => {
    const icon = new Image();
    icon.src = link.href;
    await icon.decode();
  });
  // The viewer removes the loading indicator only after eframe starts.
  await page.locator('#scope').waitFor();
  await page.locator('#loading').waitFor({state: 'detached'});
  assert.equal(await page.evaluate(() => window.workers), 0, 'startup must not generate any demo');
  async function openPicker() {
    await page.locator('#scope').focus();
    const discovery = !standalone && page.waitForResponse(r => r.url().endsWith('/api/v3/analysis'));
    await page.keyboard.press('o');
    if (discovery) assert.equal((await discovery).status(), 200);
  }
  await openPicker();
  const initial = posts;
  await page.evaluate(() => { replies.length = 0; });
  const files = page.locator('#files');
  await files.setInputFiles({ name: 'local-12:30:00.sigmf-data', mimeType: 'application/octet-stream',
    buffer: Buffer.alloc(65536, Buffer.from([64,0,0,64,192,0,0,192])) });
  await page.waitForFunction(() => replies.some(r => r.text.includes('local-12:30:00.sigmf-meta')));
  // Use the same file input as “Add files…” to supplement the first selection.
  await page.locator('#companions').setInputFiles({ name: 'local-12:30:00.sigmf-meta', mimeType: 'application/json',
    buffer: Buffer.from(JSON.stringify({
      global: {'core:version':'1.2.6', 'core:datatype':'ci8', 'core:sample_rate':1e6,
        'core:dataset':'local-12:30:00.sigmf-data'},
      captures: [{'core:sample_start':0}], annotations: []
    })) });
  await page.waitForFunction(() => {
    // A missing-file reply can also contain the dataset name. Require the same
    // worker to produce a spectrum before accepting the open.
    const opened = replies.find(r => r.text.includes('local-12:30:00.sigmf-data'));
    return opened && replies.some(r => r.worker === opened.worker && r.size > 32768);
  });
  assert.equal(posts, initial, 'browser local analysis must not send files or analysis requests');

  await openPicker();
  const before = posts;
  const pair = (name, stamp) => [
    {name:name + '.sigmf-meta', mimeType:'application/json', buffer:Buffer.from(JSON.stringify({
      global:{'core:version':'1.2.6','core:datatype':'ci8','core:sample_rate':1e6},
      captures:[{'core:sample_start':0,'core:datetime':stamp}],
      annotations:[{'core:sample_start':100,'core:sample_count':500,'core:label':name + ' burst'}]
    }))},
    {name:name + '.sigmf-data', mimeType:'application/octet-stream', buffer:Buffer.alloc(65536, 32)}
  ];
  await files.setInputFiles([...pair('east','2026-01-01T00:00:00Z'), ...pair('west','2026-01-01T00:00:00.01Z')]);
  await page.waitForFunction(() => {
    const opened = replies.find(r => r.text.includes('2 recordings'));
    return opened && replies.some(r => r.worker === opened.worker && r.size > 32768);
  });
  await page.waitForFunction(() => replies.some(r => r.text.includes('east burst') && r.text.includes('west burst')));
  assert(!await page.evaluate(() => replies.some(r => r.text.includes('core:datatype'))));
  await page.keyboard.press('m');
  await page.waitForFunction(() => replies.some(r => r.text.includes('core:datatype')));
  await page.keyboard.press('Escape');
  assert.equal(posts, before, 'local multi-open must stay in the browser');
  if (standalone) assert.equal(posts, 0, 'static hosting must never contact an analysis server');
} finally {
  await browser.close();
}
