// Run from the workspace, but launch the server with no dist/ in its working directory.
import assert from 'node:assert/strict';
import { spawn, spawnSync, execFile, execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, writeFileSync, rmSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { promisify } from 'node:util';
import { once } from 'node:events';
import { createInterface } from 'node:readline';

const binary = resolve(process.argv[2]);
const build = execFileSync(binary, ['--version'], {encoding:'utf8'});
assert.match(build, /^sigmund-server \S+/);
if (process.env.SIGMUND_RELEASE_TAG) {
  assert.equal(build.split(/\r?\n/)[0], 'sigmund-server ' + process.env.SIGMUND_RELEASE_TAG.slice(1));
}
const dir = mkdtempSync(join(tmpdir(), 'sigmund test '));
const path = join(dir, 'tone.sigmf-meta');
writeFileSync(path, JSON.stringify({
  global: {'core:version':'1.2.6', 'core:datatype':'ci8', 'core:sample_rate':1e6},
  captures: [{'core:sample_start':0, 'core:frequency':42e6}],
  annotations: [{'core:sample_start':1024,'core:label':'Tone','core:comment':'Test carrier'}]
}));
writeFileSync(join(dir, 'tone.sigmf-data'), Buffer.alloc(65536, Buffer.from([64,0,0,64,192,0,0,192])));

// Keep the developer's server configuration out of the temporary test server.
const env = {...process.env};
for (const key of ['CONFIG','BIND','DEFAULT_BIND','LIBRARIES']) delete env['SIGMUND_' + key];

async function check(args, test, settings = {}) {
  const server = spawn(binary, args,
    {cwd:dir, env:{...env, SIGMUND_DEFAULT_BIND:'127.0.0.1:0', ...settings}, stdio:['ignore','pipe','inherit']});
  const exit = once(server, 'exit');
  const lines = createInterface({input:server.stdout});
  try {
    const [line] = await Promise.race([
      once(lines, 'line', {signal:AbortSignal.timeout(15000)}),
      exit.then(() => { throw Error('Server exited during startup'); })
    ]);
    await test(line.match(/http:\/\/127\.0\.0\.1:\d+/)[0], line);
  } finally {
    server.kill();
    await exit;
  }
}

try {
  const defaults = execFileSync(binary, ['--dump-config'],
    {encoding:'utf8', env:{...env, SIGMUND_CONFIG:'missing.toml'}});
  writeFileSync(join(dir, 'server.toml'), defaults);
  await check(['--config','server.toml'], async (_, line) => assert.match(line, /0 libraries/));
  writeFileSync(join(dir, 'server.toml'), 'bimd = "127.0.0.1:0"');
  const invalid = spawnSync(binary, ['--config','server.toml'], {cwd:dir, env, encoding:'utf8', timeout:5000});
  assert.notEqual(invalid.status, 0);
  assert.match(invalid.stderr, /unknown field.*bimd/);

  writeFileSync(join(dir, 'server.toml'), 'bind = "127.0.0.1:0"\n[libraries]\nLab = "."\n');
  await check(['--config','server.toml'], async url => {
    for (const [name, mime] of [['index.html','text/html'],['sigmund.ico','image/x-icon'],
        ['worker.js','text/javascript'],['sigmund.js','text/javascript'],
        ['sigmund_bg.wasm','application/wasm']]) {
      const res = await fetch(url + '/' + (name === 'index.html' ? '' : name));
      assert.equal(res.status, 200);
      assert.equal(res.headers.get('content-type').split(';')[0], mime);
      assert.deepEqual(Buffer.from(await res.arrayBuffer()), readFileSync(join('dist',name)));
    }
    assert.equal((await fetch(url + '/tone.sigmf-data')).status, 404);
    execFileSync('cargo',['test','--locked','-p','sigmund-server','desktop_matches_server','--','--ignored'],
      {stdio:'inherit', env:{...process.env, SIGMUND_TEST_URL:url, SIGMUND_TEST_PATH:path}});
  }, {SIGMUND_CONFIG:'missing.toml', SIGMUND_DEFAULT_BIND:'invalid'});
  if (process.argv.includes('--browser')) {
    await check([], async url => {
      await promisify(execFile)(process.execPath,['scripts/browser.mjs'],
        {env:{...process.env,SIGMUND_TEST_URL:url}});
    });
  }
  // An embedded build always serves the bundled viewer, even beside a local dist/.
  mkdirSync(join(dir, 'dist'));
  writeFileSync(join(dir, 'dist', 'index.html'), 'local viewer');
  writeFileSync(join(dir, 'server.toml'), 'bind = "invalid"\n[libraries]\nLab = "."\n');
  const settings = {SIGMUND_CONFIG:'server.toml', SIGMUND_BIND:'127.0.0.1:0',
    SIGMUND_LIBRARIES:'First=.\nSecond=s3://example/data/'};
  await check([], async (url, line) => {
    assert.match(line, /2 libraries/);
    assert.equal(await (await fetch(url)).text(), readFileSync(join('dist','index.html'), 'utf8'));
  }, settings);
  await check(['--bind', '127.0.0.1:0', '--library', 'Lab=.'], async (_, line) => {
    assert.match(line, /1 libraries/);
  }, {...settings, SIGMUND_BIND:'invalid'});
} finally {
  rmSync(dir, {recursive:true, force:true});
}
