import { chromium } from '../target/browser/node_modules/playwright-core/index.mjs';

const browser = await chromium.launch({
  channel: process.platform === 'win32' ? 'msedge' : 'chrome',
  args: ['--enable-unsafe-webgpu', '--use-angle=swiftshader', '--enable-unsafe-swiftshader']
});
try {
  const page = await browser.newPage();
  page.on('pageerror', console.error);
  page.on('console', msg => console.log(msg.text()));
  await page.goto('http://127.0.0.1:8080/');
  // The viewer removes the loading indicator only after eframe starts.
  await page.locator('#scope').waitFor();
  await page.locator('#loading').waitFor({state: 'detached'});
} finally {
  await browser.close();
}
