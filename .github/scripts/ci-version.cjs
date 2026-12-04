const fs = require('node:fs');
const { execFileSync } = require('node:child_process');

const component = process.env.COMPONENT;
const mode = process.env.MODE;
const semver = /^\d+\.\d+\.\d+$/;
const fail = (message) => {
  console.error(`::error::${message}`);
  process.exit(1);
};
if (process.env.SELECTION_ERROR) fail(process.env.SELECTION_ERROR);
const compare = (a, b) => {
  const x = a.split('.').map(Number);
  const y = b.split('.').map(Number);
  return x[0] - y[0] || x[1] - y[1] || x[2] - y[2];
};
const required = [
  `${component}/Cargo.toml`,
  'agent/protocol/VERSION',
  ...(component === 'master' ? ['web/package.json'] : []),
];
const missing = required.filter((file) => !fs.existsSync(file));
if (missing.length) fail(`组件文件不齐备：${missing.join('、')}`);

const manifest = `${component}/Cargo.toml`;
const metadata = JSON.parse(execFileSync('cargo', ['metadata', '--no-deps', '--format-version', '1', '--manifest-path', manifest], { encoding: 'utf8' }));
const bins = metadata.packages.filter((pkg) => pkg.targets.some((target) => target.kind.includes('bin')));
const versions = [...new Set(bins.map((pkg) => pkg.version))];
if (versions.length !== 1 || !semver.test(versions[0])) fail(`${manifest} 内二进制包必须使用一致的 X.Y.Z 版本`);
const version = versions[0];

let webVersion;
if (component === 'master') {
  webVersion = JSON.parse(fs.readFileSync('web/package.json', 'utf8')).version;
  if (!semver.test(webVersion)) fail('web/package.json 版本必须为 X.Y.Z');
}
const protocolRaw = fs.readFileSync('agent/protocol/VERSION', 'utf8');
if (!/^[1-9]\d*\n?$/.test(protocolRaw)) fail('agent/protocol/VERSION 必须为单行正整数');
const protocol = protocolRaw.trimEnd();

const gh = (args) => execFileSync('gh', args, { encoding: 'utf8' });
const prefix = `${component}-v`;
const published = mode === 'pull_request' ? [] :
  gh(['api', '--paginate', '--jq', '.[] | {tag_name, draft, prerelease, published_at} | tojson | @base64', `repos/${process.env.GH_REPO}/releases`])
    .split('\n').filter(Boolean)
    .map((line) => JSON.parse(Buffer.from(line, 'base64').toString('utf8')));
const highest = published
  .filter((release) => !release.draft && !release.prerelease && release.published_at && release.tag_name.startsWith(prefix))
  .map((release) => release.tag_name.slice(prefix.length))
  .filter((value) => semver.test(value))
  .sort((a, b) => compare(b, a))[0];

let releaseVersion = version;
if (mode === 'stable') {
  if (highest && component === 'master') {
    const previousWeb = JSON.parse(gh(['api', '-H', 'Accept: application/vnd.github.raw', `repos/${process.env.GH_REPO}/contents/web/package.json?ref=${prefix}${highest}`])).version;
    if (previousWeb !== webVersion && version === highest) fail(`网页版本由 ${previousWeb} 变为 ${webVersion}，主控版本必须变化`);
  }
  if (highest && compare(version, highest) <= 0) fail(`组件版本 ${version} 必须高于已发布的正式版 ${highest}`);
} else {
  const [major, minor, patch] = (highest ?? version).split('.').map(Number);
  const next = `${major}.${minor}.${patch + 1}`;
  const base = highest && compare(version, next) > 0 ? version : next;
  releaseVersion = `${base}+${process.env.GITHUB_SHA.slice(0, 8)}`;
}
const outputs = {
  release_version: releaseVersion,
  tag: prefix + releaseVersion,
  protocol_version: protocol,
  verified: '版本规则（§11.1）',
  ...(webVersion ? { web_version: webVersion } : {}),
};
const lines = Object.entries(outputs).map(([key, value]) => `${key}=${value}`);
fs.appendFileSync(process.env.GITHUB_OUTPUT, lines.join('\n') + '\n');
console.log(lines.join('\n'));
