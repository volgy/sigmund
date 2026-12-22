export function validateNotes(text) {
  const bullets = text.match(/^[-*] +\S/gm) ?? [];
  if (bullets.length < 1 || bullets.length > 6 || text.trim().split(/\s+/).length > 200) {
    throw Error('Write 1–6 change bullets (- or *) and keep the release notes within 200 words');
  }
  if (/\b(?:TODO|TBD|FIXME)\b/i.test(text)) throw Error('Replace placeholders in the release notes');
}

export function releaseKind(version, onMain) {
  const match = /^(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)(?:-(alpha|beta|rc)\.(?:0|[1-9]\d*))?$/.exec(version);
  if (!match) throw Error('Expected X.Y.Z with optional -alpha.N, -beta.N or -rc.N');
  if (match[1]) return 'prerelease';
  if (!onMain) throw Error('Stable releases require the current main commit. Use an alpha, beta or rc on other branches.');
  return 'stable';
}

export function plan(version, sha, tag, onMain) {
  if (!tag) {
    const short = sha.slice(0, 8);
    return {kind: 'development', version: version + '-dev.' + short, image: 'dev-' + short};
  }
  if (tag !== 'v' + version) throw Error('Tag must match the workspace version');
  return {kind: releaseKind(version, onMain), version, image: version};
}
