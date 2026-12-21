// cargo-release invokes this hook from the root package. CI checks the tagged commit independently.
import { execFileSync } from 'node:child_process';
import { appendFileSync } from 'node:fs';
import { plan, releaseKind } from './release-policy.mjs';

const git = (...args) => execFileSync('git', args, {encoding: 'utf8'}).trim();
const env = process.env;
if (process.argv[2] !== '--ci') {
  releaseKind(env.NEW_VERSION, git('branch', '--show-current') === 'main');
} else {
  const metadata = execFileSync('cargo', ['metadata', '--locked', '--no-deps', '--format-version', '1']);
  const { version } = JSON.parse(metadata).packages.find(p => p.name === 'sigmund');
  const sha = git('rev-parse', 'HEAD');
  const tag = env.GITHUB_EVENT_NAME === 'push' && env.GITHUB_REF_TYPE === 'tag'
    ? env.GITHUB_REF_NAME : undefined;
  const build = plan(version, sha, tag, !!tag && sha === git('rev-parse', 'refs/remotes/origin/main'));
  if (tag) appendFileSync(env.GITHUB_ENV, 'SIGMUND_RELEASE_TAG=' + tag + '\n');
  for (const [key, value] of Object.entries(build)) {
    appendFileSync(env.GITHUB_OUTPUT, key + '=' + value + '\n');
  }
}
