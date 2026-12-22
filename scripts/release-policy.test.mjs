import { test } from 'node:test';
import assert from 'node:assert/strict';
import { plan, validateNotes } from './release-policy.mjs';

test('release notes contain a short list of changes', () => {
  validateNotes('## Changes\n\n- Edit selection bounds.\n* Copy frequencies.\n');
  validateNotes('- A change.\n'.repeat(6));
  for (const notes of ['', '## Changes', '-   \nNext line', '- A change.\n'.repeat(7), '- ' + 'word '.repeat(200)]) {
    assert.throws(() => validateNotes(notes), /bullets/);
  }
  assert.throws(() => validateNotes('- TODO: describe this change'), /placeholders/);
});

const sha = 'abcdef0123456789';
test('development packages and images identify their commit on any branch', () => {
  for (const main of [true, false]) {
    assert.deepEqual(plan('1.2.3', sha, undefined, main), {
      kind: 'development', version: '1.2.3-dev.abcdef01', image: 'dev-abcdef01'
    });
  }
});

test('stable tags require main and an exact version match', () => {
  assert.equal(plan('1.2.3', sha, 'v1.2.3', true).kind, 'stable');
  assert.throws(() => plan('1.2.3', sha, 'v1.2.3', false), /main/);
  assert.throws(() => plan('1.2.3', sha, 'v1.2.4', true), /match/);
});

test('only numbered alpha, beta and rc tags are accepted as pre-releases', () => {
  for (const suffix of ['alpha.1', 'beta.2', 'rc.10']) {
    const version = '1.2.3-' + suffix;
    for (const main of [true, false]) {
      assert.deepEqual(plan(version, sha, 'v' + version, main), {kind: 'prerelease', version, image: version});
    }
  }
  for (const v of ['1.2.3-rc', '1.2.3-rc.01', '1.2.3-nightly.1', '1.2.3+build']) {
    assert.throws(() => plan(v, sha, 'v' + v, true));
  }
});
