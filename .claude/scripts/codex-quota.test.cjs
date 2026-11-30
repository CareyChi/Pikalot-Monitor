// codex-quota.cjs / codex-quota.new.cjs 自动化 mock 测试（不调用真实 codex）
const assert = require('assert');
const { spawnSync, execFileSync } = require('child_process');
const fs = require('fs');
const os = require('os');
const path = require('path');

const targetScript = process.env.CODEX_QUOTA_SCRIPT || path.join(__dirname, 'codex-quota.cjs');
const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'codex-quota-test-'));
const mockBin = path.join(tmpDir, 'bin');
const pidFile = path.join(tmpDir, 'hang-pids.json');
fs.mkdirSync(mockBin, { recursive: true });

// 桩脚本支持 Windows (codex.cmd) 与 POSIX (codex)
const stubJs = path.join(mockBin, 'mock-codex.cjs');
fs.writeFileSync(
  stubJs,
  `
const { spawn } = require('child_process');
const fs = require('fs');
const readline = require('readline');
const mode = process.env.MOCK_CODEX_QUOTA_MODE || 'ok';
if (process.argv[2] !== 'app-server') process.exit(2);
const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
rl.on('line', (line) => {
  let msg;
  try { msg = JSON.parse(line); } catch { return; }
  if (msg.id === 1) {
    if (mode === 'init_error') {
      process.stdout.write(JSON.stringify({ id: 1, error: { message: 'init fail' } }) + '\\n');
      return;
    }
    if (mode === 'split_utf8') {
      // 错误信息携带中文，脚本会把它原样写到 stderr，据此检验解码结果是否完整
      const s = JSON.stringify({ id: 1, error: { message: '中文分割测试' } }) + '\\n';
      const b = Buffer.from(s, 'utf8');
      const idx = b.indexOf(Buffer.from('中', 'utf8'));
      const splitAt = idx + 1; // 落在“中”的 3 字节 UTF-8 序列内部
      if (idx < 0 || (b[splitAt] & 0xc0) !== 0x80) {
        process.stderr.write('invalid utf8 split point\\n');
        process.exit(3);
      }
      process.stdout.write(b.subarray(0, splitAt));
      setTimeout(() => process.stdout.write(b.subarray(splitAt)), 20);
      return;
    }
    if (mode === 'early_exit') {
      process.stderr.write('boom early');
      process.exit(2);
    }
    if (mode === 'hang') {
      const grandChild = spawn(process.execPath, ['-e', 'setInterval(() => {}, 1000)'], {
        stdio: 'ignore',
        windowsHide: true,
      });
      if (process.env.MOCK_PID_FILE) {
        fs.writeFileSync(
          process.env.MOCK_PID_FILE,
          JSON.stringify({ stubPid: process.pid, childPid: grandChild.pid }) + '\\n',
          'utf8',
        );
      }
      setInterval(() => {}, 1000);
      return;
    }
    process.stdout.write(JSON.stringify({ id: 1, result: {} }) + '\\n');
  } else if (msg.id === 2) {
    if (mode === 'bad_fields') {
      process.stdout.write(JSON.stringify({ id: 2, result: { rateLimits: { primary: { usedPercent: 10 }, secondary: { usedPercent: 20, resetsAt: 200 } } } }) + '\\n');
      return;
    }
    process.stdout.write(JSON.stringify({
      id: 2,
      result: { rateLimits: { primary: { usedPercent: 12, resetsAt: 1700000000 }, secondary: { usedPercent: 34, resetsAt: 1700086400 } } },
    }) + '\\n');
  }
});
`,
  'utf8',
);

if (process.platform === 'win32') {
  fs.writeFileSync(
    path.join(mockBin, 'codex.cmd'),
    `@echo off\r\n"${process.execPath}" "${stubJs}" %*\r\n`,
    'utf8',
  );
} else {
  const sh = path.join(mockBin, 'codex');
  fs.writeFileSync(sh, `#!/usr/bin/env sh\nexec "${process.execPath}" "${stubJs}" "$@"\n`, 'utf8');
  fs.chmodSync(sh, 0o755);
}

function runCase(mode, extraEnv = {}) {
  return spawnSync(process.execPath, [targetScript], {
    encoding: 'utf8',
    env: {
      ...process.env,
      PATH: mockBin + path.delimiter + (process.env.PATH || ''),
      MOCK_CODEX_QUOTA_MODE: mode,
      ...extraEnv,
    },
  });
}

function isPidAlive(pid) {
  if (!Number.isInteger(pid) || pid <= 0) return false;
  if (process.platform === 'win32') {
    const res = spawnSync('tasklist', ['/FI', `PID eq ${pid}`, '/FO', 'CSV', '/NH'], {
      encoding: 'utf8',
      windowsHide: true,
    });
    const out = res.stdout || '';
    return out
      .split(/\r?\n/)
      .some((line) => new RegExp(`^"[^"]+","${pid}"`).test(line.trim()));
  }
  try {
    process.kill(pid, 0);
    return true;
  } catch (e) {
    return e && e.code === 'EPERM';
  }
}

function forceKillPid(pid) {
  if (!Number.isInteger(pid) || pid <= 0) return;
  if (process.platform === 'win32') {
    try {
      execFileSync('taskkill', ['/F', '/T', '/PID', String(pid)], { stdio: 'ignore', windowsHide: true });
    } catch (e) {}
    return;
  }
  try { process.kill(pid, 'SIGKILL'); } catch (e) {}
}

let passed = 0;
let trackedHangPids = [];
try {
  // 1. 正常返回
  let r = runCase('ok');
  assert.strictEqual(r.status, 0, 'ok status: ' + r.stderr);
  assert.strictEqual(r.stdout.trim(), '12 1700000000 34 1700086400');
  passed++;

  // 2. 多字节 UTF-8 分片边界：桩在“中”的 3 字节序列内部切开响应，中文须完整解码后原样输出到 stderr
  {
    const sample = Buffer.from(JSON.stringify({ id: 1, error: { message: '中文分割测试' } }) + '\n', 'utf8');
    const splitAt = sample.indexOf(Buffer.from('中', 'utf8')) + 1;
    assert.strictEqual(sample[splitAt] & 0xc0, 0x80, '切分点必须位于多字节 UTF-8 字符内部');
  }
  r = runCase('split_utf8');
  assert.strictEqual(r.status, 1, 'split_utf8 status: ' + r.stderr);
  assert.ok(r.stderr.includes('中文分割测试'), '分片后的中文应完整解码，实际 stderr：' + r.stderr);
  assert.ok(!r.stderr.includes('�'), '分片后不应出现替换字符 U+FFFD：' + r.stderr);
  passed++;

  // 3. 缺字段不返回 0 和 undefined
  r = runCase('bad_fields');
  assert.strictEqual(r.status, 1);
  assert.strictEqual(r.stdout.trim(), '');
  assert.ok(r.stderr.includes('未取到额度数据'));
  passed++;

  // 4. initialize 报错
  r = runCase('init_error');
  assert.strictEqual(r.status, 1);
  assert.ok(r.stderr.includes('initialize 失败'));
  passed++;

  // 5. 提前退出
  r = runCase('early_exit');
  assert.strictEqual(r.status, 1);
  assert.ok(r.stderr.includes('提前退出'));
  assert.ok(r.stderr.includes('boom early'));
  passed++;

  // 6. 超时退出并终止子进程及其进程树
  r = runCase('hang', { CODEX_QUOTA_TIMEOUT_MS: '300', MOCK_PID_FILE: pidFile });
  assert.strictEqual(r.status, 1);
  assert.ok(r.stderr.includes('查询超时'));
  assert.ok(fs.existsSync(pidFile), 'hang 桩应写出子进程 PID 文件');
  const recorded = JSON.parse(fs.readFileSync(pidFile, 'utf8'));
  assert.ok(Number.isInteger(recorded.stubPid) && recorded.stubPid > 0, '应记录合法的 stubPid');
  assert.ok(Number.isInteger(recorded.childPid) && recorded.childPid > 0, '应记录合法的 childPid');
  trackedHangPids = [recorded.stubPid, recorded.childPid];
  assert.strictEqual(isPidAlive(recorded.stubPid), false, `超时后 stub 进程 ${recorded.stubPid} 应已退出`);
  assert.strictEqual(isPidAlive(recorded.childPid), false, `超时后子进程 ${recorded.childPid} 应已退出`);
  passed++;

  console.log(`PASS: codex-quota tests (${passed}/6)`);
} finally {
  for (const pid of trackedHangPids) {
    if (isPidAlive(pid)) forceKillPid(pid);
  }
  fs.rmSync(tmpDir, { recursive: true, force: true });
}
