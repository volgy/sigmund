// Run from the workspace, but launch the server with no dist/ in its working directory.
import assert from 'node:assert/strict';
import { spawn, execFile, execFileSync } from 'node:child_process';
import { mkdtempSync, writeFileSync, rmSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { promisify } from 'node:util';
import { once } from 'node:events';
import { createInterface } from 'node:readline';

const build = execFileSync(resolve(process.argv[2]), ['--version'], {encoding:'utf8'});
assert.match(build, /^sigmund-server \S+/);
if (process.env.SIGMUND_RELEASE_TAG) {
  assert.equal(build.split(/\r?\n/)[0], 'sigmund-server ' + process.env.SIGMUND_RELEASE_TAG.slice(1));
}
const dir = mkdtempSync(join(tmpdir(), 'sigmund test '));
const path = join(dir, 'tone.sigmf-meta');
writeFileSync(path, JSON.stringify({
  global: {'core:version':'1.2.6', 'core:datatype':'ci8', 'core:sample_rate':1e6},
  captures: [{'core:sample_start':0, 'core:frequency':42e6}], annotations: []
}));
writeFileSync(join(dir, 'tone.sigmf-data'), Buffer.alloc(65536, Buffer.from([64,0,0,64,192,0,0,192])));

async function check(args, test) {
  const server = spawn(resolve(process.argv[2]), ['--bind','127.0.0.1:0',...args],
    {cwd:dir, stdio:['ignore','pipe','inherit']});
  const exit = once(server, 'exit');
  const lines = createInterface({input:server.stdout});
  try {
    const [line] = await Promise.race([
      once(lines, 'line', {signal:AbortSignal.timeout(15000)}),
      exit.then(() => { throw Error('Server exited during startup'); })
    ]);
    await test(line.match(/http:\/\/127\.0\.0\.1:\d+/)[0]);
  } finally {
    server.kill();
    await exit;
  }
}

try {
  await check(['--library','Lab='+dir], async url => {
    for (const [name, mime] of [['index.html','text/html'],['worker.js','text/javascript'],
        ['sigmund.js','text/javascript'],['sigmund_bg.wasm','application/wasm']]) {
      const res = await fetch(url + '/' + (name === 'index.html' ? '' : name));
      assert.equal(res.status, 200);
      assert.equal(res.headers.get('content-type').split(';')[0], mime);
      assert.deepEqual(Buffer.from(await res.arrayBuffer()), readFileSync(join('dist',name)));
    }
    assert.equal((await fetch(url + '/tone.sigmf-data')).status, 404);
    execFileSync('cargo',['test','--locked','-p','sigmund-server','desktop_matches_server','--','--ignored'],
      {stdio:'inherit', env:{...process.env, SIGMUND_TEST_URL:url, SIGMUND_TEST_PATH:path}});
  });
  if (process.argv.includes('--browser')) {
    await check([], async url => {
      await promisify(execFile)(process.execPath,['scripts/browser.mjs'],
        {env:{...process.env,SIGMUND_TEST_URL:url}});
    });
  }
  const override = mkdtempSync(join(tmpdir(),'sigmund-web-'));
  try {
    writeFileSync(join(override, 'index.html'), 'custom viewer');
    await check(['--web', override], async url => {
      assert.equal(await (await fetch(url)).text(), 'custom viewer');
    });
  } finally {
    rmSync(override,{recursive:true,force:true});
  }
} finally {
  rmSync(dir, {recursive:true, force:true});
}
