const fs = require('node:fs');
const { execFileSync, spawnSync } = require('node:child_process');
const mode = process.env.MODE;
const head = process.env.GITHUB_SHA;
const label = { master: '主控', agent: '节点端' };
// 组件的文件构成：专属文件（存在即视为已开始）与齐备所需文件（专属文件加共享文件）。
// agent/protocol/VERSION 为共享文件；管理脚本独立检查，不参与二进制发版。
const COMPONENTS = {
  master: {
    tagRe: /^master-v\d+\.\d+\.\d+(\+[0-9a-f]+)?$/i,
    own: ['master/Cargo.toml', 'web/package.json'],
    required: ['master/Cargo.toml', 'web/package.json', 'agent/protocol/VERSION'],
    // 改动路径映射（api.md §11.2）：master/、web/ 发主控；agent/protocol/ 两者都发
    touches: (p) => p.startsWith('master/') || p.startsWith('web/')
      || p.startsWith('agent/protocol/') || ['script/manager.rs', 'script/online.sh'].includes(p),
  },
  agent: {
    tagRe: /^agent-v\d+\.\d+\.\d+(\+[0-9a-f]+)?$/i,
    own: ['agent/Cargo.toml'],
    required: ['agent/Cargo.toml', 'agent/protocol/VERSION'],
    // agent/ 发节点端；agent/protocol/ 两者都发
    touches: (p) => p.startsWith('agent/') || ['script/manager.rs', 'script/online.sh', 'script/online.ps1'].includes(p),
  },
};
const fail = (msg) => {
  console.log(`::error::${msg}`);
  process.exit(1);
};
const input = {
  master: process.env.INPUT_MASTER === 'true',
  agent: process.env.INPUT_AGENT === 'true',
};
// 齐备状态：ready（全部所需文件存在）、partial（已开始但不齐备）、absent（全部专属文件缺失）
const status = {};
for (const c of Object.keys(COMPONENTS)) {
  const spec = COMPONENTS[c];
  const missing = spec.required.filter((f) => !fs.existsSync(f));
  const started = spec.own.some((f) => fs.existsSync(f));
  let state = 'ready';
  if (missing.length > 0) state = started ? 'partial' : 'absent';
  status[c] = { state, missing };
}
if (mode === 'stable' && !input.master && !input.agent) fail('正式版未选择任何组件');
// git merge-base --is-ancestor：0 为是祖先，1 为不是，其他退出码原样报错
const isAncestor = (ancestor, descendant) => {
  const r = spawnSync('git', ['merge-base', '--is-ancestor', ancestor, descendant], { encoding: 'utf8' });
  if (r.status === 0) return true;
  if (r.status === 1) return false;
  throw new Error(`git merge-base 失败（退出码 ${r.status}）：${(r.stderr || '').trim()}`);
};
// 开发版：改动基线按组件取最近一次已发布版本（开发版或正式版）的标签所指提交；从未发布过的组件视为有改动
const eventBase = mode === 'pull_request' ? process.env.PR_BASE : process.env.PUSH_BEFORE;
const paths = mode === 'stable' ? [] : execFileSync('git', eventBase && !/^0+$/.test(eventBase)
  ? ['-c', 'core.quotePath=false', 'diff', '--no-renames', '--name-only', eventBase, head]
  : ['-c', 'core.quotePath=false', 'ls-tree', '-r', '--name-only', head], { encoding: 'utf8' })
  .split('\n').filter((p) => p && !p.startsWith('docs/') && !p.endsWith('.md'));
const ciChanged = paths.some((p) => p.startsWith('.github/workflows/') || p.startsWith('.github/scripts/'));
const touched = { master: false, agent: false };
const errors = { master: '', agent: '' };
if (mode === 'pull_request') {
  for (const c of Object.keys(COMPONENTS)) touched[c] = paths.some(COMPONENTS[c].touches);
}
if (mode === 'dev') {
  const releases = fs.readFileSync(process.env.RELEASES_FILE, 'utf8').split('\n').filter((l) => l !== '')
    .map((l) => JSON.parse(Buffer.from(l, 'base64').toString('utf8')));
  for (const c of Object.keys(COMPONENTS)) {
    if (status[c].state === 'absent') continue;
    try {
      const last = releases
        .filter((r) => !r.draft && r.published_at && COMPONENTS[c].tagRe.test(r.tag_name))
        .sort((a, b) => (a.published_at < b.published_at ? 1 : a.published_at > b.published_at ? -1 : 0))[0];
      if (last === undefined) {
        touched[c] = true;
        console.log(`::notice::${label[c]}从未发布，视为有改动`);
        continue;
      }
      // 以标签解析提交：网页手工发布时 target_commitish 可能是分支名；标签解析失败由 git 直接报错
      const base = execFileSync('git', ['rev-parse', '--verify', `${last.tag_name}^{commit}`], { encoding: 'utf8' }).trim();
      if (isAncestor(base, head)) {
        // --no-renames：移出组件目录的重命名按删除加新增计入；docs/ 与 *.md 不计入改动
        const names = execFileSync('git', ['-c', 'core.quotePath=false', 'diff', '--no-renames', '--name-only', base, head], { encoding: 'utf8' })
          .split('\n')
          .filter((p) => p !== '' && !(p.startsWith('docs/') || p.endsWith('.md')));
        touched[c] = names.some(COMPONENTS[c].touches);
        console.log(`${label[c]}改动基线 ${base}（${last.tag_name}），参与判定的改动 ${names.length} 个，触发：${touched[c]}`);
      } else if (isAncestor(head, base)) {
        // 当前提交是基线的祖先：较旧的运行晚执行，该组件的改动已由更新的基线发布，跳过
        console.log(`::notice::${label[c]}：当前提交 ${head} 是基线 ${last.tag_name}（${base}）的祖先（较旧的运行晚执行），跳过该组件`);
      } else {
        throw new Error(`${label[c]}改动基线 ${last.tag_name}（${base}）与当前提交 ${head} 互不为祖先（历史被改写），无法计算改动`);
      }
    } catch (error) {
      errors[c] = String(error.message).replace(/\s+/g, ' ');
      console.log(`::warning::${label[c]}改动检测失败：${errors[c]}`);
    }
  }
  if (!touched.master && !touched.agent) console.log('::notice::本次推送没有需要发版的组件改动');
}
const release = { master: false, agent: false };
const build = { master: false, agent: false };
for (const c of Object.keys(COMPONENTS)) {
  const selected = mode === 'stable' ? input[c] : touched[c] || ciChanged || Boolean(errors[c]);
  if (status[c].state === 'absent' && mode !== 'stable') {
    console.log(`::notice::${label[c]}尚未开始，不构建、不发版`);
    continue;
  }
  build[c] = selected;
  release[c] = selected && !errors[c] && (mode === 'stable' || (mode === 'dev' && touched[c]));
}
// 管理脚本独立检查；CI 改动验证两端，但不会因此发布未改动的组件。
const shell = mode === 'stable' ? input.master || input.agent : ciChanged || paths.some((p) => p.startsWith('script/') && p.endsWith('.sh'));
const ps = mode === 'stable' ? input.agent : ciChanged || paths.some((p) => p.startsWith('script/') && p.endsWith('.ps1'));
const scripts = fs.existsSync('script') ? fs.readdirSync('script') : [];
const lines = [
  `error_master=${errors.master}`,
  `error_agent=${errors.agent}`,
  `release_master=${release.master}`,
  `release_agent=${release.agent}`,
  `build_master=${build.master}`,
  `build_agent=${build.agent}`,
  `scripts=${shell && scripts.some((p) => p.endsWith('.sh'))}`,
  `ps_scripts=${ps && scripts.some((p) => p.endsWith('.ps1'))}`,
];
fs.appendFileSync(process.env.GITHUB_OUTPUT, lines.map((l) => `${l}\n`).join(''));
console.log(lines.join('\n'));
