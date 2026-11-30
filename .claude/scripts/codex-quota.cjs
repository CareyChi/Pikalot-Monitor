// 查询 Codex 账号当前额度（与 Codex 交互界面 /status 显示的数据同源），不调用模型。
// 做法：以 stdio 启动 `codex app-server`，依次发送 initialize、initialized、account/rateLimits/read。
//
// 用法：node .claude/scripts/codex-quota.cjs
// 成功时输出一行并以 0 退出：<5h已用%> <5h重置Unix秒> <周已用%> <周重置Unix秒>
// 失败或 30 秒内无响应时以 1 退出，错误信息写到 stderr。

const { spawn, execFileSync } = require('child_process');

const TIMEOUT_MS = Number(process.env.CODEX_QUOTA_TIMEOUT_MS) || 30000;
const child = spawn('codex', ['app-server'], { stdio: ['pipe', 'pipe', 'pipe'], shell: true, windowsHide: true });
child.stdout.setEncoding('utf8');
child.stderr.setEncoding('utf8');
child.stdin.on('error', () => {});

let buf = '';
let stderr = '';
let finished = false;
let childClosed = false;
let pendingCode = 1;
let forceExitTimer = null;

function killChildTree() {
  if (process.platform === 'win32' && child.pid) {
    try {
      execFileSync('taskkill', ['/F', '/T', '/PID', String(child.pid)], { stdio: 'ignore', windowsHide: true });
      return;
    } catch (e) {}
  }
  try { child.kill(); } catch (e) {}
}

function finish(code, out) {
  if (finished) return;
  finished = true;
  pendingCode = code;
  clearTimeout(timeoutTimer);
  if (out) process.stdout.write(out + '\n');
  // 关闭 stdin 让 app-server 自行退出，避免在 Windows 上只杀掉外层 shell 而留下子进程
  try { child.stdin.end(); } catch (e) {}
  if (childClosed) {
    process.exit(code);
    return;
  }
  forceExitTimer = setTimeout(() => {
    killChildTree();
    process.exit(code);
  }, 500);
}

function send(msg) {
  try { child.stdin.write(JSON.stringify(msg) + '\n'); } catch (e) {}
}

child.stdout.on('data', (chunk) => {
  buf += chunk;
  let i;
  while ((i = buf.indexOf('\n')) >= 0) {
    const line = buf.slice(0, i).trim();
    buf = buf.slice(i + 1);
    if (!line) continue;
    let msg;
    try { msg = JSON.parse(line); } catch (e) { continue; }
    if (msg.id === 1) {
      if (msg.error) { process.stderr.write('initialize 失败：' + JSON.stringify(msg.error) + '\n'); return finish(1); }
      send({ method: 'initialized' });
      send({ id: 2, method: 'account/rateLimits/read', params: { excludeResetCreditDetails: true } });
    } else if (msg.id === 2) {
      const rl = msg.result && msg.result.rateLimits;
      const p = rl && rl.primary;
      const s = rl && rl.secondary;
      if (
        msg.error ||
        !p ||
        !s ||
        !Number.isFinite(p.usedPercent) ||
        !Number.isFinite(p.resetsAt) ||
        !Number.isFinite(s.usedPercent) ||
        !Number.isFinite(s.resetsAt)
      ) {
        process.stderr.write('未取到额度数据：' + JSON.stringify(msg.error || msg.result) + '\n');
        return finish(1);
      }
      finish(0, [p.usedPercent, p.resetsAt, s.usedPercent, s.resetsAt].join(' '));
    }
  }
});
child.stderr.on('data', (d) => { stderr += d; });
child.on('error', (e) => { process.stderr.write('启动 codex app-server 失败：' + e.message + '\n'); finish(1); });
child.on('close', () => {
  childClosed = true;
  if (finished) {
    clearTimeout(forceExitTimer);
    process.exit(pendingCode);
    return;
  }
  process.stderr.write('codex app-server 提前退出\n' + stderr.slice(-2000));
  finish(1);
});

send({ id: 1, method: 'initialize', params: { clientInfo: { name: 'codex-run-quota', version: '1.0.0' } } });
const timeoutTimer = setTimeout(() => { process.stderr.write('查询超时\n'); finish(1); }, TIMEOUT_MS);
