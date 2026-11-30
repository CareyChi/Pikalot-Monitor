#!/usr/bin/env bash
# codex-run.sh / codex-run.new.sh 收件箱与状态机 mock 测试脚本（不调用真实 codex 或真实 API）

set -u

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(git -C "$SCRIPT_DIR" rev-parse --show-toplevel)"
TARGET_SCRIPT="${CODEX_RUN_SCRIPT:-$SCRIPT_DIR/codex-run.sh}"
case "$TARGET_SCRIPT" in
  /*|[A-Za-z]:/*|[A-Za-z]:\\*) ;;
  *) TARGET_SCRIPT="$ROOT/$TARGET_SCRIPT" ;;
esac

if [ ! -f "$TARGET_SCRIPT" ]; then
  echo "被测脚本不存在：$TARGET_SCRIPT" >&2
  exit 2
fi

TMP_DIR="$(mktemp -d)"
MOCK_BIN="$TMP_DIR/bin"
MOCK_STATE="$TMP_DIR/mock"
TRACKED_PIDS="$TMP_DIR/tracked_pids"
mkdir -p "$MOCK_BIN" "$MOCK_STATE"
: > "$TRACKED_PIDS"

PASS_COUNT=0
FAIL_COUNT=0

cleanup() {
  local pid=""
  if [ -f "$TRACKED_PIDS" ]; then
    while IFS= read -r pid; do
      [ -n "$pid" ] || continue
      if [ -r "/proc/$pid/winpid" ]; then
        local winpid
        winpid="$(cat "/proc/$pid/winpid" 2>/dev/null || true)"
        [ -n "$winpid" ] && command -v taskkill >/dev/null 2>&1 && taskkill //F //T //PID "$winpid" > /dev/null 2>&1 || true
      fi
      kill "$pid" 2>/dev/null || true
    done < "$TRACKED_PIDS"
  fi
  if [ -f "$TMP_DIR/tracked_winpids" ] && command -v taskkill >/dev/null 2>&1; then
    while IFS= read -r pid; do
      [ -n "$pid" ] || continue
      taskkill //F //T //PID "$pid" > /dev/null 2>&1 || true
    done < "$TMP_DIR/tracked_winpids"
  fi
  rm -rf "$ROOT/.claude/codex-runs"/codex-test-*
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT INT TERM

track_pid() {
  [ -n "${1:-}" ] && printf '%s\n' "$1" >> "$TRACKED_PIDS"
}

track_winpid() {
  [ -n "${1:-}" ] && printf '%s\n' "$1" >> "$TMP_DIR/tracked_winpids"
}

cat > "$MOCK_BIN/mock-app-server.cjs" <<'EOF'
const fs = require('fs');
const path = require('path');
const readline = require('readline');

const mockDir = process.env.MOCK_CODEX_DIR || '';
const rlFile = mockDir ? path.join(mockDir, 'rate_limits.json') : '';

function loadRateLimits() {
  const now = Math.floor(Date.now() / 1000);
  const fallback = {
    primary: { usedPercent: 10, resetsAt: now + 3600 },
    secondary: { usedPercent: 15, resetsAt: now + 86400 },
  };
  if (!rlFile || !fs.existsSync(rlFile)) return fallback;
  try {
    return JSON.parse(fs.readFileSync(rlFile, 'utf8'));
  } catch (e) {
    return fallback;
  }
}

const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
rl.on('line', (line) => {
  const trimmed = line.trim();
  if (!trimmed) return;
  let msg;
  try { msg = JSON.parse(trimmed); } catch (e) { return; }
  if (msg.id === 1) {
    process.stdout.write(JSON.stringify({ id: 1, result: {} }) + '\n');
  } else if (msg.id === 2) {
    process.stdout.write(JSON.stringify({ id: 2, result: { rateLimits: loadRateLimits() } }) + '\n');
  }
});
EOF

cat > "$MOCK_BIN/codex" <<'EOF'
#!/usr/bin/env bash
set -u
MOCK_DIR="${MOCK_CODEX_DIR:?}"

if [ "${1:-}" = "app-server" ]; then
  exec node "$(dirname "$0")/mock-app-server.cjs"
fi

sub="${1:-}"
shift || true
is_resume=0
if [ "$sub" = "exec" ] && [ "${1:-}" = "resume" ]; then
  is_resume=1
  shift
elif [ "$sub" != "exec" ]; then
  echo "mock codex unsupported subcommand: $sub" >&2
  exit 2
fi

out_file=""
args_copy=("$@")
i=0
while [ "$i" -lt "${#args_copy[@]}" ]; do
  if [ "${args_copy[$i]}" = "-o" ] && [ $((i + 1)) -lt "${#args_copy[@]}" ]; then
    out_file="${args_copy[$((i + 1))]}"
    break
  fi
  i=$((i + 1))
done

count_file="$MOCK_DIR/count"
# 原子取号，避免极端情况下并发调用串号
n=1
if mkdir "$MOCK_DIR/count.lock" 2>/dev/null; then
  n=$(( $(cat "$count_file" 2>/dev/null || echo 0) + 1 ))
  printf '%s\n' "$n" > "$count_file"
  rmdir "$MOCK_DIR/count.lock" 2>/dev/null || true
else
  sleep 0.05
  n=$(( $(cat "$count_file" 2>/dev/null || echo 0) + 1 ))
  printf '%s\n' "$n" > "$count_file"
fi

stdin_data="$(cat)"
printf '%s\n' "$stdin_data" > "$MOCK_DIR/call-${n}.stdin"
{
  printf 'mode=%s\n' "$([ "$is_resume" = "1" ] && echo resume || echo start)"
  printf 'cwd=%s\n' "$PWD"
  for a in "${args_copy[@]}"; do
    printf 'arg=%s\n' "$a"
  done
} > "$MOCK_DIR/call-${n}.meta"
printf 'call=%s mode=%s out=%s\n' "$n" "$([ "$is_resume" = "1" ] && echo resume || echo start)" "$out_file" >> "$MOCK_DIR/invocations.log"

sid_file="$MOCK_DIR/session_id"
sid="$(cat "$sid_file" 2>/dev/null || echo '11111111-2222-3333-4444-555555555555')"
echo "session id: $sid"
echo "workdir: $PWD"

if [ -f "$MOCK_DIR/call-${n}.hold" ]; then
  hold_flag="$MOCK_DIR/call-${n}.release"
  waited=0
  while [ ! -f "$hold_flag" ] && [ "$waited" -lt 150 ]; do
    sleep 0.1
    waited=$((waited + 1))
  done
fi

if [ -f "$MOCK_DIR/call-${n}.spawn_sleep" ]; then
  child_file="$MOCK_DIR/child.winpid"
  command -v cygpath >/dev/null 2>&1 && child_file="$(cygpath -m "$child_file")"
  exec node -e '
    const { spawn } = require("child_process");
    const fs = require("fs");
    const c = spawn(process.execPath, ["-e", "setInterval(() => {}, 1000)"], { stdio: "ignore" });
    fs.writeFileSync(process.argv[1], String(c.pid));
    setInterval(() => {}, 1000);
  ' "$child_file"
fi

if [ -f "$MOCK_DIR/call-${n}.sleep" ]; then
  sleep "$(cat "$MOCK_DIR/call-${n}.sleep")"
fi

if [ -f "$MOCK_DIR/call-${n}.stdout" ]; then
  cat "$MOCK_DIR/call-${n}.stdout"
fi

exit_code=0
if [ -f "$MOCK_DIR/call-${n}.exit" ]; then
  exit_code="$(cat "$MOCK_DIR/call-${n}.exit")"
fi

if [ -n "$out_file" ]; then
  printf 'mock result call %s\n' "$n" > "$out_file"
fi
exit "$exit_code"
EOF
chmod +x "$MOCK_BIN/codex" "$MOCK_BIN/mock-app-server.cjs"

cat > "$MOCK_BIN/codex.cmd" <<'EOF'
@echo off
if "%1"=="app-server" (
  node "%~dp0mock-app-server.cjs"
) else (
  bash "%~dp0codex" %*
)
EOF

export PATH="$MOCK_BIN:$PATH"
export MOCK_CODEX_DIR="$MOCK_STATE"

reset_mock() {
  rm -rf "$MOCK_STATE"
  mkdir -p "$MOCK_STATE"
}

write_rate_limits() {
  local p_used="$1" p_offset="$2" s_used="$3" s_offset="$4"
  local now
  now="$(date +%s)"
  cat > "$MOCK_STATE/rate_limits.json" <<EOF
{
  "primary": { "usedPercent": $p_used, "resetsAt": $((now + p_offset)) },
  "secondary": { "usedPercent": $s_used, "resetsAt": $((now + s_offset)) }
}
EOF
}

run_cmd() {
  bash "$TARGET_SCRIPT" "$@"
}

assert_eq() {
  local actual="$1" expected="$2" msg="$3"
  if [ "$actual" != "$expected" ]; then
    echo "  ASSERTION FAILED: $msg (expected='$expected', actual='$actual')" >&2
    return 1
  fi
}

assert_contains() {
  local file="$1" needle="$2" msg="$3"
  if ! grep -Fq "$needle" "$file" 2>/dev/null; then
    echo "  ASSERTION FAILED: $msg (missing '$needle' in $file)" >&2
    return 1
  fi
}

assert_not_contains() {
  local file="$1" needle="$2" msg="$3"
  if grep -Fq "$needle" "$file" 2>/dev/null; then
    echo "  ASSERTION FAILED: $msg (unexpected '$needle' in $file)" >&2
    return 1
  fi
}

wait_for_file() {
  local f="$1" tries=0
  while [ ! -f "$f" ] && [ "$tries" -lt 100 ]; do
    sleep 0.1
    tries=$((tries + 1))
  done
  [ -f "$f" ]
}

wait_for_absent() {
  local f="$1" tries=0
  while [ -e "$f" ] && [ "$tries" -lt 50 ]; do
    sleep 0.1
    tries=$((tries + 1))
  done
  [ ! -e "$f" ]
}

run_test() {
  local name="$1"
  shift
  reset_mock
  if "$@"; then
    echo "PASS: $name"
    PASS_COUNT=$((PASS_COUNT + 1))
  else
    echo "FAIL: $name"
    FAIL_COUNT=$((FAIL_COUNT + 1))
  fi
}

# 1. 运行中多次 amend（文本、stdin、-f 文件，以及第二轮执行期间继续追加）
test_running_multiple_amends() {
  local id="codex-test-running"
  local dir="$ROOT/.claude/codex-runs/$id"
  rm -rf "$dir"
  mkdir -p "$dir"
  printf '实现测试任务\n' > "$dir/prompt.md"

  touch "$MOCK_STATE/call-1.hold"
  touch "$MOCK_STATE/call-2.hold"

  local out
  out="$(run_cmd start "$id" workspace-write gpt-6.2-sol medium)" || return 1
  assert_eq "$out" "STARTED $id" "start 输出" || return 1

  wait_for_file "$MOCK_STATE/call-1.stdin" || { echo "  call-1 未启动" >&2; return 1; }

  local w_out
  w_out="$(CODEX_RUN_WAIT_SECONDS=1 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  assert_eq "$w_out" "RUNNING" "运行中 wait 应返回 RUNNING" || return 1

  local a1 a2 a3
  a1="$(run_cmd amend "$id" "修正一：文本参数")" || return 1
  assert_eq "$a1" "QUEUED $id" "第 1 次运行中 amend" || return 1

  a2="$(printf '修正二：标准输入\n' | run_cmd amend "$id" -)" || return 1
  assert_eq "$a2" "QUEUED $id" "第 2 次运行中 amend" || return 1

  local amend_file="$TMP_DIR/amend3.md"
  printf '修正三：文件参数\n' > "$amend_file"
  a3="$(run_cmd amend "$id" -f "$amend_file")" || return 1
  assert_eq "$a3" "QUEUED $id" "第 3 次运行中 amend" || return 1

  # 放行第 1 轮，进入第 2 轮处理前 3 条修正；第 2 轮运行期间再发第 4 条
  touch "$MOCK_STATE/call-1.release"
  wait_for_file "$MOCK_STATE/call-2.stdin" || { echo "  call-2 未启动" >&2; return 1; }

  local a4
  a4="$(run_cmd amend "$id" "修正四：续跑期间追加")" || return 1
  assert_eq "$a4" "QUEUED $id" "第 2 轮期间追加 amend" || return 1

  touch "$MOCK_STATE/call-2.release"
  w_out="$(CODEX_RUN_WAIT_SECONDS=15 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  assert_eq "$w_out" "DONE 0" "全部轮次结束后 wait 应返回 DONE 0" || return 1
  wait_for_absent "$dir/worker-pid" || { echo "  正常结束后 worker 应移除自身 worker-pid" >&2; return 1; }

  assert_eq "$(cat "$MOCK_STATE/count")" "3" "共应执行 3 轮 codex" || return 1
  assert_contains "$MOCK_STATE/call-2.meta" "mode=resume" "call-2 为 resume" || return 1
  assert_contains "$MOCK_STATE/call-2.meta" "arg=11111111-2222-3333-4444-555555555555" "call-2 携带原 session" || return 1
  assert_contains "$MOCK_STATE/call-2.meta" "arg=model_reasoning_effort=medium" "call-2 保留 effort" || return 1
  assert_contains "$MOCK_STATE/call-2.stdin" "修正一：文本参数" "call-2 包含修正一" || return 1
  assert_contains "$MOCK_STATE/call-2.stdin" "修正二：标准输入" "call-2 包含修正二" || return 1
  assert_contains "$MOCK_STATE/call-2.stdin" "修正三：文件参数" "call-2 包含修正三" || return 1
  assert_contains "$MOCK_STATE/call-3.stdin" "修正四：续跑期间追加" "call-3 包含修正四" || return 1
  [ ! -s "$dir/inbox.md" ] || { echo "  结束后 inbox.md 应为空" >&2; return 1; }
  [ ! -f "$dir/inbox.processing" ] || { echo "  结束后不应残留 inbox.processing" >&2; return 1; }
  assert_eq "$(cat "$dir/result.md")" "mock result call 3" "result.md 为最后一轮结果" || return 1
}

# 2. 结束后 amend 自动唤醒，以及唤醒前校验失败不写入 inbox.md
test_amend_after_done_and_precheck() {
  local id="codex-test-auto-resume"
  local dir="$ROOT/.claude/codex-runs/$id"
  rm -rf "$dir"
  mkdir -p "$dir"
  printf '初始任务\n' > "$dir/prompt.md"

  run_cmd start "$id" read-only gpt-6-luna max >/dev/null || return 1
  local w_out
  w_out="$(CODEX_RUN_WAIT_SECONDS=10 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  assert_eq "$w_out" "DONE 0" "首轮完成" || return 1

  local res
  res="$(run_cmd amend "$id" "结束后追加修正")" || return 1
  assert_eq "$res" "RESUMED $id" "结束后 amend 应输出 RESUMED" || return 1

  w_out="$(CODEX_RUN_WAIT_SECONDS=10 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  assert_eq "$w_out" "DONE 0" "自动唤醒轮完成" || return 1
  assert_eq "$(cat "$MOCK_STATE/count")" "2" "应触发第 2 轮 resume" || return 1
  assert_contains "$MOCK_STATE/call-2.meta" 'arg=sandbox_mode="read-only"' "保留 read-only 沙箱" || return 1
  assert_contains "$MOCK_STATE/call-2.stdin" "结束后追加修正" "第 2 轮收到修正内容" || return 1

  # 唤醒前校验失败（缺少 model）不得在 inbox.md 留下本次写入
  rm -f "$dir/model"
  local rc=0
  run_cmd amend "$id" "校验失败不应写入" >/dev/null 2>&1 || rc=$?
  assert_eq "$rc" "2" "缺运行参数应返回 2" || return 1
  assert_not_contains "$dir/inbox.md" "校验失败不应写入" "校验失败不得写 inbox.md" || return 1

  # 唤醒前校验失败（缺少 codex 命令）不得在 inbox.md 留下本次写入
  printf 'gpt-6-luna\n' > "$dir/model"
  local no_codex_path="" path_part=""
  IFS=: read -ra path_parts <<< "$PATH"
  for path_part in "${path_parts[@]}"; do
    [ -n "$path_part" ] || continue
    [ "$path_part" = "$MOCK_BIN" ] && continue
    if [ -e "$path_part/codex" ] || [ -e "$path_part/codex.exe" ] || [ -e "$path_part/codex.cmd" ]; then
      continue
    fi
    no_codex_path="${no_codex_path:+$no_codex_path:}$path_part"
  done
  rc=0
  PATH="$no_codex_path" bash "$TARGET_SCRIPT" amend "$id" "缺codex不应写入" >/dev/null 2>&1 || rc=$?
  assert_eq "$rc" "3" "缺少 codex 应返回 3" || return 1
  assert_not_contains "$dir/inbox.md" "缺codex不应写入" "缺少 codex 不得写 inbox.md" || return 1
}

# 3. amend 轮次非 0 / QUOTA 时 inbox.processing 回写，QUEUED (status=...) 与 resume 后继续处理
test_amend_failure_and_quota_restore() {
  local id="codex-test-amend-quota"
  local dir="$ROOT/.claude/codex-runs/$id"
  rm -rf "$dir"
  mkdir -p "$dir"
  printf '配额测试任务\n' > "$dir/prompt.md"

  touch "$MOCK_STATE/call-1.hold"
  printf '1\n' > "$MOCK_STATE/call-2.exit"
  printf 'Error: usage limit exceeded (429)\n' > "$MOCK_STATE/call-2.stdout"
  write_rate_limits 100 3600 20 86400

  run_cmd start "$id" workspace-write gpt-6.2-sol medium >/dev/null || return 1
  wait_for_file "$MOCK_STATE/call-1.stdin" || return 1

  run_cmd amend "$id" "待保留修正A" >/dev/null || return 1
  touch "$MOCK_STATE/call-1.release"

  local w_out
  w_out="$(CODEX_RUN_WAIT_SECONDS=15 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  case "$w_out" in
    "QUOTA 5h "*) ;;
    *)
      echo "  ASSERTION FAILED: amend 轮次额度耗尽应返回 QUOTA 5h ...，实际：$w_out" >&2
      return 1
      ;;
  esac

  assert_eq "$(cat "$dir/status")" "1" "status 应为 1" || return 1
  [ ! -f "$dir/inbox.processing" ] || { echo "  失败后应回写并移除 inbox.processing" >&2; return 1; }
  assert_contains "$dir/inbox.md" "待保留修正A" "inbox.processing 已回写到 inbox.md" || return 1

  local q_out
  q_out="$(run_cmd amend "$id" "待保留修正B")" || return 1
  assert_eq "$q_out" "QUEUED $id (status=1)" "非 0 状态下 amend 输出 QUEUED (status=1)" || return 1
  assert_eq "$(cat "$dir/status")" "1" "QUEUED 不得破坏原有 status" || return 1

  # 额度恢复后 resume，验证先续跑原任务再消费 inbox.md 中两条修正
  write_rate_limits 10 3600 20 86400
  local r_out
  r_out="$(run_cmd resume "$id")" || return 1
  assert_eq "$r_out" "STARTED $id" "resume 输出 STARTED" || return 1

  w_out="$(CODEX_RUN_WAIT_SECONDS=15 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  assert_eq "$w_out" "DONE 0" "resume 后应完成全部收件箱修正" || return 1
  assert_eq "$(cat "$MOCK_STATE/count")" "4" "应有 start(1) + amend失败(2) + resume(3) + amend消费(4)" || return 1
  assert_contains "$MOCK_STATE/call-4.stdin" "待保留修正A" "call-4 包含回写的修正A" || return 1
  assert_contains "$MOCK_STATE/call-4.stdin" "待保留修正B" "call-4 包含后追加的修正B" || return 1

  # 再验证 amend 轮次普通非 0 退出（无 quota 字样）返回 DONE 2 并回写 inbox.processing
  printf '2\n' > "$MOCK_STATE/call-5.exit"
  run_cmd amend "$id" "普通失败回写" >/dev/null || return 1
  w_out="$(CODEX_RUN_WAIT_SECONDS=15 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  assert_eq "$w_out" "DONE 2" "普通非 0 应返回 DONE 2" || return 1
  assert_contains "$dir/inbox.md" "普通失败回写" "普通非 0 失败后回写 inbox.md" || return 1
}

# 4. TIMEOUT 清理进程树、等待旧 worker 写完 status，以及 resume 清理残留锁并合并 inbox.processing
test_timeout_and_resume_no_race() {
  local id="codex-test-timeout"
  local dir="$ROOT/.claude/codex-runs/$id"
  rm -rf "$dir"
  mkdir -p "$dir"
  printf '超时测试任务\n' > "$dir/prompt.md"

  touch "$MOCK_STATE/call-1.spawn_sleep"
  run_cmd start "$id" workspace-write gpt-6.2-sol medium >/dev/null || return 1
  wait_for_file "$MOCK_STATE/child.winpid" || { echo "  子进程 PID 未生成" >&2; return 1; }
  local child_winpid
  child_winpid="$(cat "$MOCK_STATE/child.winpid")"
  track_winpid "$child_winpid"

  local w_out
  w_out="$(CODEX_RUN_MAX_SECONDS=1 CODEX_RUN_WAIT_SECONDS=10 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  assert_eq "$w_out" "TIMEOUT" "超时后 wait 应返回 TIMEOUT" || return 1

  [ -f "$dir/status" ] || { echo "  TIMEOUT 返回时旧 worker 应已写完 status" >&2; return 1; }
  if command -v tasklist >/dev/null 2>&1 && tasklist //FI "PID eq $child_winpid" //NH 2>/dev/null | grep -Fq " $child_winpid "; then
    echo "  ASSERTION FAILED: taskkill 应已清理 mock codex 的子进程树 ($child_winpid)" >&2
    return 1
  fi
  if [ -f "$dir/worker-pid" ] && kill -0 "$(cat "$dir/worker-pid" 2>/dev/null)" 2>/dev/null; then
    echo "  ASSERTION FAILED: TIMEOUT 返回时旧 worker 应已退出" >&2
    return 1
  fi

  # 模拟异常遗留 inbox.processing 与死锁 .inbox.lock，验证 resume 清理并合并回 inbox.md，且不被旧 worker 覆盖
  printf '超时前遗留的修正\n' > "$dir/inbox.processing"
  mkdir -p "$dir/.inbox.lock"
  printf '999999\n' > "$dir/.inbox.lock/pid"
  printf '0.2\n' > "$MOCK_STATE/call-2.sleep"

  local r_out
  r_out="$(run_cmd resume "$id")" || return 1
  assert_eq "$r_out" "STARTED $id" "TIMEOUT 后 resume 应启动成功" || return 1

  w_out="$(CODEX_RUN_WAIT_SECONDS=15 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  assert_eq "$w_out" "DONE 0" "resume 后应返回 DONE 0（不被旧 worker 覆盖）" || return 1
  assert_contains "$MOCK_STATE/call-3.stdin" "超时前遗留的修正" "遗留 inbox.processing 应在 resume 后被合并执行" || return 1
  [ ! -f "$dir/inbox.processing" ] || { echo "  完成后不应残留 inbox.processing" >&2; return 1; }
}

# 5. 残留锁自动恢复、锁超时不得放行、release 只释放自己的锁
test_lock_recovery_and_timeout() {
  local id="codex-test-lock"
  local dir="$ROOT/.claude/codex-runs/$id"
  rm -rf "$dir"
  mkdir -p "$dir"
  printf '锁测试任务\n' > "$dir/prompt.md"

  run_cmd start "$id" workspace-write gpt-6.2-sol medium >/dev/null || return 1
  local w_out
  w_out="$(CODEX_RUN_WAIT_SECONDS=10 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  assert_eq "$w_out" "DONE 0" "首轮完成" || return 1

  # 场景 A：死锁（持锁 PID 不存在）应自动清理并恢复
  mkdir -p "$dir/.inbox.lock"
  printf '999999\n' > "$dir/.inbox.lock/pid"
  local res
  res="$(run_cmd amend "$id" "死锁恢复后修正")" || return 1
  assert_eq "$res" "RESUMED $id" "死锁自动恢复后应 RESUMED" || return 1
  w_out="$(CODEX_RUN_WAIT_SECONDS=10 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  assert_eq "$w_out" "DONE 0" "死锁恢复后执行完成" || return 1

  # 场景 B：真实持锁进程存活时，超时不得放行、不得删除他人锁、不得写入 inbox.md
  mkdir -p "$dir/.inbox.lock"
  sleep 15 &
  local holder_pid=$!
  track_pid "$holder_pid"
  printf '%s\n' "$holder_pid" > "$dir/.inbox.lock/pid"
  kill -0 "$holder_pid" 2>/dev/null || { echo "  测试前置条件失败：持锁进程在 amend 前已退出" >&2; rm -rf "$dir/.inbox.lock"; return 1; }

  local rc=0
  CODEX_RUN_LOCK_TRIES=3 run_cmd amend "$id" "锁超时不应写入" >/dev/null 2>&1 || rc=$?
  if [ "$rc" = "0" ]; then
    echo "  ASSERTION FAILED: 持锁冲突超时应返回非 0" >&2
    kill "$holder_pid" 2>/dev/null || true
    return 1
  fi
  [ -d "$dir/.inbox.lock" ] || { echo "  ASSERTION FAILED: 超时不得删除他人持有的锁目录" >&2; kill "$holder_pid" 2>/dev/null || true; return 1; }
  assert_eq "$(cat "$dir/.inbox.lock/pid" 2>/dev/null)" "$holder_pid" "他人持锁 PID 应保持不变" || { kill "$holder_pid" 2>/dev/null || true; return 1; }
  assert_not_contains "$dir/inbox.md" "锁超时不应写入" "锁超时不得写入 inbox.md" || { kill "$holder_pid" 2>/dev/null || true; return 1; }

  kill "$holder_pid" 2>/dev/null || true
  wait "$holder_pid" 2>/dev/null || true
  rm -rf "$dir/.inbox.lock"
}

# 6. amend 参数解析收窄与严格校验
test_amend_arg_parsing() {
  local id="codex-test-args"
  local dir="$ROOT/.claude/codex-runs/$id"
  rm -rf "$dir"
  mkdir -p "$dir"
  printf '参数解析测试\n' > "$dir/prompt.md"

  run_cmd start "$id" workspace-write gpt-6.2-sol medium >/dev/null || return 1
  local w_out
  w_out="$(CODEX_RUN_WAIT_SECONDS=10 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  assert_eq "$w_out" "DONE 0" "首轮完成" || return 1

  local rc=0
  rc=0; run_cmd amend "$id" >/dev/null 2>&1 || rc=$?
  assert_eq "$rc" "2" "缺少第 3 参数应报 usage (exit 2)" || return 1

  rc=0; run_cmd amend "$id" -f >/dev/null 2>&1 || rc=$?
  assert_eq "$rc" "2" "-f 缺文件参数应报 usage (exit 2)" || return 1

  rc=0; run_cmd amend "$id" -f "$TMP_DIR/missing-amend.md" >/dev/null 2>&1 || rc=$?
  assert_eq "$rc" "2" "-f 文件不存在应报错 (exit 2)" || return 1

  rc=0; run_cmd amend "$id" -x foo >/dev/null 2>&1 || rc=$?
  assert_eq "$rc" "2" "非法 4 参数应报 usage (exit 2)" || return 1

  rc=0; run_cmd amend "$id" "   " >/dev/null 2>&1 || rc=$?
  assert_eq "$rc" "2" "纯空白内容应报错 (exit 2)" || return 1

  # 3 参数传入工作区中恰好存在的文件名，也必须按字面文本发送而非读取该文件
  local existing_rel="package.json"
  [ -f "$ROOT/$existing_rel" ] || existing_rel=".gitignore"
  local res
  res="$(cd "$ROOT" && run_cmd amend "$id" "$existing_rel")" || return 1
  assert_eq "$res" "RESUMED $id" "3 参数同名文件按字面文本发送" || return 1
  w_out="$(CODEX_RUN_WAIT_SECONDS=10 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  assert_eq "$w_out" "DONE 0" "第 2 轮完成" || return 1
  assert_contains "$MOCK_STATE/call-2.stdin" "$existing_rel" "call-2 应收到字面文本 $existing_rel" || return 1
  assert_not_contains "$MOCK_STATE/call-2.stdin" '"scripts"' "不应误读文件内容" || return 1

  # 支持 --amend 传运行目录路径
  res="$(run_cmd --amend "$dir" "目录形式参数")" || return 1
  assert_eq "$res" "RESUMED $id" "--amend 支持目录路径" || return 1
  w_out="$(CODEX_RUN_WAIT_SECONDS=10 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  assert_eq "$w_out" "DONE 0" "第 3 轮完成" || return 1
  assert_contains "$MOCK_STATE/call-3.stdin" "目录形式参数" "call-3 收到目录形式 amend" || return 1
}

# 7. 强杀 worker 后 wait 不得 RUNNING，应返回非 0 DONE、清理孤儿进程、回写 inbox.processing，且允许 resume
test_kill_worker_recovery() {
  local id="codex-test-kill-worker"
  local dir="$ROOT/.claude/codex-runs/$id"
  rm -rf "$dir"
  mkdir -p "$dir"
  printf '强杀 worker 恢复测试\n' > "$dir/prompt.md"

  touch "$MOCK_STATE/call-1.hold"
  touch "$MOCK_STATE/call-2.hold"

  run_cmd start "$id" workspace-write gpt-6.2-sol medium >/dev/null || return 1
  wait_for_file "$MOCK_STATE/call-1.stdin" || return 1

  run_cmd amend "$id" "强杀前待处理修正" >/dev/null || return 1
  touch "$MOCK_STATE/call-1.release"
  wait_for_file "$MOCK_STATE/call-2.stdin" || return 1
  wait_for_file "$dir/worker-pid" || return 1
  wait_for_file "$dir/pid" || return 1

  local wpid cpid
  wpid="$(cat "$dir/worker-pid")"
  cpid="$(cat "$dir/pid")"
  track_pid "$wpid"
  track_pid "$cpid"

  kill -9 "$wpid" 2>/dev/null || true
  sleep 0.2

  [ ! -f "$dir/status" ] || { echo "  强杀前不应已有 status" >&2; return 1; }
  [ ! -f "$dir/timeout" ] || { echo "  强杀后不应有 timeout" >&2; return 1; }

  local w_out
  w_out="$(CODEX_RUN_WAIT_SECONDS=5 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  assert_eq "$w_out" "DONE 1" "强杀 worker 后 wait 应返回 DONE 1（不得 RUNNING）" || return 1
  assert_eq "$(cat "$dir/status" 2>/dev/null)" "1" "强杀恢复后应写入非 0 status" || return 1
  assert_contains "$dir/log.txt" "worker 异常退出" "log.txt 应写明 worker 异常退出" || return 1
  [ ! -f "$dir/inbox.processing" ] || { echo "  恢复后不应残留 inbox.processing" >&2; return 1; }
  assert_contains "$dir/inbox.md" "强杀前待处理修正" "遗留 inbox.processing 应恢复到 inbox.md" || return 1
  if kill -0 "$cpid" 2>/dev/null; then
    echo "  ASSERTION FAILED: 孤儿 codex 子进程 ($cpid) 应已被清理" >&2
    return 1
  fi

  local r_out
  r_out="$(run_cmd resume "$id")" || return 1
  assert_eq "$r_out" "STARTED $id" "强杀恢复后 resume 应可执行" || return 1
  w_out="$(CODEX_RUN_WAIT_SECONDS=15 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  assert_eq "$w_out" "DONE 0" "resume 后应完成全部轮次" || return 1
  assert_contains "$MOCK_STATE/call-4.stdin" "强杀前待处理修正" "resume 后应继续消费恢复的修正" || return 1
}

# 8. worker 获取收件箱锁失败直接返回（无 status/timeout）时，wait 不得 RUNNING 且允许 resume
test_worker_lock_failure_recovery() {
  local id="codex-test-lock-fail"
  local dir="$ROOT/.claude/codex-runs/$id"
  rm -rf "$dir"
  mkdir -p "$dir"
  printf '锁失败退出恢复测试\n' > "$dir/prompt.md"

  touch "$MOCK_STATE/call-1.hold"
  CODEX_RUN_LOCK_TRIES=2 run_cmd start "$id" workspace-write gpt-6.2-sol medium >/dev/null || return 1
  wait_for_file "$MOCK_STATE/call-1.stdin" || return 1
  wait_for_file "$dir/worker-pid" || return 1

  local wpid
  wpid="$(cat "$dir/worker-pid")"
  track_pid "$wpid"

  # 持住 .inbox.lock 迫使 worker 获取锁失败直接退出
  mkdir -p "$dir/.inbox.lock"
  sleep 15 &
  local holder_pid=$!
  track_pid "$holder_pid"
  printf '%s\n' "$holder_pid" > "$dir/.inbox.lock/pid"

  touch "$MOCK_STATE/call-1.release"
  local tries=0
  while kill -0 "$wpid" 2>/dev/null && [ "$tries" -lt 50 ]; do
    sleep 0.1
    tries=$((tries + 1))
  done

  kill "$holder_pid" 2>/dev/null || true
  wait "$holder_pid" 2>/dev/null || true
  rm -rf "$dir/.inbox.lock"

  [ ! -f "$dir/status" ] || { echo "  worker 锁失败直接返回时不应已有 status" >&2; return 1; }
  [ ! -f "$dir/timeout" ] || { echo "  worker 锁失败直接返回时不应有 timeout" >&2; return 1; }

  local w_out
  w_out="$(CODEX_RUN_WAIT_SECONDS=5 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  assert_eq "$w_out" "DONE 1" "锁失败退出后 wait 不得 RUNNING，应返回 DONE 1" || return 1
  assert_eq "$(cat "$dir/status" 2>/dev/null)" "1" "status 应为非 0" || return 1
  assert_contains "$dir/log.txt" "worker 异常退出" "log.txt 应写明异常退出原因" || return 1

  local r_out
  r_out="$(run_cmd resume "$id")" || return 1
  assert_eq "$r_out" "STARTED $id" "异常恢复后 resume 应可执行" || return 1
  w_out="$(CODEX_RUN_WAIT_SECONDS=15 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  assert_eq "$w_out" "DONE 0" "resume 后应执行完成" || return 1
}

# 9. inbox.processing 回写临时写入或替换失败时，必须保留源文件并返回非 0
test_restore_processing_inbox_failure() {
  local id="codex-test-restore-fail"
  local dir="$ROOT/.claude/codex-runs/$id"
  rm -rf "$dir"
  mkdir -p "$dir"
  printf '回写失败测试\n' > "$dir/prompt.md"

  printf '1\n' > "$MOCK_STATE/call-1.exit"
  run_cmd start "$id" workspace-write gpt-6.2-sol medium >/dev/null || return 1
  local w_out
  w_out="$(CODEX_RUN_WAIT_SECONDS=10 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  assert_eq "$w_out" "DONE 1" "首轮按预期非 0 退出" || return 1

  printf '待回写修正A\n' > "$dir/inbox.processing"
  printf '已有收件箱B\n' > "$dir/inbox.md"

  # 场景 A：临时文件无法创建（同名目录占位）
  mkdir -p "$dir/inbox.restore.tmp"
  local rc=0
  run_cmd resume "$id" >/dev/null 2>&1 || rc=$?
  if [ "$rc" = "0" ]; then
    echo "  ASSERTION FAILED: 临时写入失败时 resume 应返回非 0" >&2
    rmdir "$dir/inbox.restore.tmp" 2>/dev/null || true
    return 1
  fi
  [ -f "$dir/inbox.processing" ] || { echo "  临时写入失败后必须保留 inbox.processing" >&2; rmdir "$dir/inbox.restore.tmp" 2>/dev/null || true; return 1; }
  assert_contains "$dir/inbox.processing" "待回写修正A" "inbox.processing 内容未丢失" || { rmdir "$dir/inbox.restore.tmp" 2>/dev/null || true; return 1; }
  assert_contains "$dir/inbox.md" "已有收件箱B" "inbox.md 原内容未丢失" || { rmdir "$dir/inbox.restore.tmp" 2>/dev/null || true; return 1; }
  assert_contains "$dir/log.txt" "failed to write restore temp file" "log.txt 应记录临时写入失败" || { rmdir "$dir/inbox.restore.tmp" 2>/dev/null || true; return 1; }
  rmdir "$dir/inbox.restore.tmp" 2>/dev/null || true

  # 场景 B：替换 inbox.md 失败（测试钩子）
  rc=0
  CODEX_RUN_FAIL_RESTORE_REPLACE=1 run_cmd resume "$id" >/dev/null 2>&1 || rc=$?
  if [ "$rc" = "0" ]; then
    echo "  ASSERTION FAILED: 替换失败时 resume 应返回非 0" >&2
    return 1
  fi
  [ -f "$dir/inbox.processing" ] || { echo "  替换失败后必须保留 inbox.processing" >&2; return 1; }
  assert_contains "$dir/inbox.processing" "待回写修正A" "替换失败后 inbox.processing 内容未丢失" || return 1
  assert_contains "$dir/inbox.md" "已有收件箱B" "替换失败后 inbox.md 原内容未破坏" || return 1
  [ ! -f "$dir/inbox.restore.tmp" ] || { echo "  替换失败后应清理临时文件" >&2; return 1; }
  assert_contains "$dir/log.txt" "failed to replace inbox.md" "log.txt 应记录替换失败" || return 1

  # 恢复正常后再次 resume，两条修正均应合并执行
  local r_out
  r_out="$(run_cmd resume "$id")" || return 1
  assert_eq "$r_out" "STARTED $id" "恢复正常后 resume 应成功" || return 1
  w_out="$(CODEX_RUN_WAIT_SECONDS=15 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  assert_eq "$w_out" "DONE 0" "恢复后应执行完成" || return 1
  [ ! -f "$dir/inbox.processing" ] || { echo "  完成后不应残留 inbox.processing" >&2; return 1; }
  assert_contains "$MOCK_STATE/call-3.stdin" "待回写修正A" "call-3 应包含待回写修正A" || return 1
  assert_contains "$MOCK_STATE/call-3.stdin" "已有收件箱B" "call-3 应包含已有收件箱B" || return 1
}

# 10. 同一任务并发两次 start，只有一个成功、另一个被拒
test_concurrent_start_mutex() {
  local id="codex-test-concurrent-start"
  local dir="$ROOT/.claude/codex-runs/$id"
  rm -rf "$dir"
  mkdir -p "$dir"
  printf '并发 start 互斥测试\n' > "$dir/prompt.md"

  touch "$MOCK_STATE/call-1.hold"

  local out1="$TMP_DIR/start1.out" out2="$TMP_DIR/start2.out"
  local rc1_file="$TMP_DIR/start1.rc" rc2_file="$TMP_DIR/start2.rc"

  (
    rc=0
    run_cmd start "$id" workspace-write gpt-6.2-sol medium > "$out1" 2>&1 || rc=$?
    printf '%s\n' "$rc" > "$rc1_file"
  ) &
  local p1=$!
  (
    rc=0
    run_cmd start "$id" workspace-write gpt-6.2-sol medium > "$out2" 2>&1 || rc=$?
    printf '%s\n' "$rc" > "$rc2_file"
  ) &
  local p2=$!

  wait "$p1" "$p2" || true
  local rc1 rc2
  rc1="$(cat "$rc1_file")"
  rc2="$(cat "$rc2_file")"

  if [ "$rc1" = "0" ] && [ "$rc2" != "0" ]; then
    assert_eq "$(cat "$out1")" "STARTED $id" "成功方输出 STARTED" || return 1
    assert_contains "$out2" "任务仍在运行" "失败方应被拒绝" || return 1
  elif [ "$rc2" = "0" ] && [ "$rc1" != "0" ]; then
    assert_eq "$(cat "$out2")" "STARTED $id" "成功方输出 STARTED" || return 1
    assert_contains "$out1" "任务仍在运行" "失败方应被拒绝" || return 1
  else
    echo "  ASSERTION FAILED: 并发 start 应恰好一个成功一个被拒 (rc1=$rc1, rc2=$rc2)" >&2
    return 1
  fi

  wait_for_file "$MOCK_STATE/call-1.stdin" || return 1
  touch "$MOCK_STATE/call-1.release"
  local w_out
  w_out="$(CODEX_RUN_WAIT_SECONDS=10 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  assert_eq "$w_out" "DONE 0" "唯一 worker 应正常完成" || return 1
  assert_eq "$(cat "$MOCK_STATE/count")" "1" "并发 start 只应启动 1 个 worker" || return 1
  [ ! -d "$dir/.task.lock" ] || { echo "  完成后不应残留 .task.lock" >&2; return 1; }
}

# 11. start 与 resume 并发时只产生一个 worker，状态不混乱
test_concurrent_start_and_resume_mutex() {
  local id="codex-test-concurrent-sr"
  local dir="$ROOT/.claude/codex-runs/$id"
  rm -rf "$dir"
  mkdir -p "$dir"
  printf '并发 start 与 resume 互斥测试\n' > "$dir/prompt.md"

  printf '1\n' > "$MOCK_STATE/call-1.exit"
  run_cmd start "$id" workspace-write gpt-6.2-sol medium >/dev/null || return 1
  local w_out
  w_out="$(CODEX_RUN_WAIT_SECONDS=10 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  assert_eq "$w_out" "DONE 1" "首轮按预期失败以准备 resume 条件" || return 1

  touch "$MOCK_STATE/call-2.hold"

  local out_s="$TMP_DIR/sr_start.out" out_r="$TMP_DIR/sr_resume.out"
  local rc_s_file="$TMP_DIR/sr_start.rc" rc_r_file="$TMP_DIR/sr_resume.rc"

  (
    rc=0
    run_cmd start "$id" workspace-write gpt-6.2-sol medium > "$out_s" 2>&1 || rc=$?
    printf '%s\n' "$rc" > "$rc_s_file"
  ) &
  local ps=$!
  (
    rc=0
    run_cmd resume "$id" > "$out_r" 2>&1 || rc=$?
    printf '%s\n' "$rc" > "$rc_r_file"
  ) &
  local pr=$!

  wait "$ps" "$pr" || true
  local rc_s rc_r
  rc_s="$(cat "$rc_s_file")"
  rc_r="$(cat "$rc_r_file")"

  if [ "$rc_s" = "0" ] && [ "$rc_r" != "0" ]; then
    assert_eq "$(cat "$out_s")" "STARTED $id" "start 成功输出 STARTED" || return 1
    assert_contains "$out_r" "任务仍在运行" "并发 resume 应被拒绝" || return 1
  elif [ "$rc_r" = "0" ] && [ "$rc_s" != "0" ]; then
    assert_eq "$(cat "$out_r")" "STARTED $id" "resume 成功输出 STARTED" || return 1
    assert_contains "$out_s" "任务仍在运行" "并发 start 应被拒绝" || return 1
  else
    echo "  ASSERTION FAILED: 并发 start/resume 应恰好一个成功一个被拒 (rc_s=$rc_s, rc_r=$rc_r)" >&2
    return 1
  fi

  wait_for_file "$MOCK_STATE/call-2.stdin" || return 1
  touch "$MOCK_STATE/call-2.release"
  w_out="$(CODEX_RUN_WAIT_SECONDS=10 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  assert_eq "$w_out" "DONE 0" "唯一 worker 应正常完成" || return 1
  assert_eq "$(cat "$MOCK_STATE/count")" "2" "并发 start/resume 只应新启动 1 个 worker" || return 1
  assert_eq "$(cat "$dir/status")" "0" "最终 status 应为 0" || return 1
  [ ! -d "$dir/.task.lock" ] || { echo "  完成后不应残留 .task.lock" >&2; return 1; }
}

# 12. 持锁者强杀遗留的过期清理锁应回收；未过期清理锁（他人正在清理）不得回收
test_stale_cleanup_lock_recovery() {
  local id="codex-test-cleanup-lock"
  local dir="$ROOT/.claude/codex-runs/$id"
  rm -rf "$dir"
  mkdir -p "$dir"
  printf '清理锁测试任务\n' > "$dir/prompt.md"

  # 场景 A：任务锁持有者已死亡，.cleanup 为 2 小时前遗留的过期目录，start 应回收后成功
  mkdir -p "$dir/.task.lock" "$dir/.task.lock.cleanup"
  printf '999999\n' > "$dir/.task.lock/pid"
  touch -d '2 hours ago' "$dir/.task.lock.cleanup"
  local rc=0 out=""
  out="$(run_cmd start "$id" workspace-write gpt-6.2-sol medium 2>/dev/null)" || rc=$?
  assert_eq "$rc" "0" "过期清理锁应被回收，start 应成功" || return 1
  assert_eq "$out" "STARTED $id" "过期清理锁回收后 start 输出 STARTED" || return 1
  [ ! -d "$dir/.task.lock.cleanup" ] || { echo "  ASSERTION FAILED: 回收后不应残留 .cleanup 目录" >&2; return 1; }
  local w_out
  w_out="$(CODEX_RUN_WAIT_SECONDS=10 CODEX_RUN_POLL_INTERVAL=1 run_cmd wait "$id")" || return 1
  assert_eq "$w_out" "DONE 0" "回收后任务应正常完成" || return 1

  # 场景 B：任务锁持有者已死亡，但 .cleanup 为他人正在进行的清理，不得回收，start 应超时失败。
  # mtime 设为未来一小时，保证整个重试期间都判定为未过期：本机一次 start 的重试耗时可超过 10 秒，若用当前时间会在重试中途过期
  mkdir -p "$dir/.task.lock" "$dir/.task.lock.cleanup"
  printf '999999\n' > "$dir/.task.lock/pid"
  touch -d '+1 hour' "$dir/.task.lock.cleanup"
  rc=0
  CODEX_RUN_LOCK_TRIES=3 run_cmd start "$id" workspace-write gpt-6.2-sol medium >/dev/null 2>&1 || rc=$?
  [ "$rc" != "0" ] || { echo "  ASSERTION FAILED: 未过期清理锁存在时 start 不应成功" >&2; return 1; }
  [ -d "$dir/.task.lock.cleanup" ] || { echo "  ASSERTION FAILED: 未过期的 .cleanup 不得被回收" >&2; return 1; }
  assert_eq "$(cat "$dir/.task.lock/pid" 2>/dev/null)" "999999" "未过期清理锁保护期内不得改动任务锁" || return 1
  rm -rf "$dir/.task.lock" "$dir/.task.lock.cleanup"
}

echo "被测脚本：$TARGET_SCRIPT"
run_test "1. 运行中多次 amend 与续跑期间追加" test_running_multiple_amends
run_test "2. 结束后 amend 自动唤醒与唤醒前校验" test_amend_after_done_and_precheck
run_test "3. amend 轮次非 0/QUOTA 回写与恢复" test_amend_failure_and_quota_restore
run_test "4. TIMEOUT 进程树清理与 resume 无竞态" test_timeout_and_resume_no_race
run_test "5. 残留锁恢复与持锁超时不放行" test_lock_recovery_and_timeout
run_test "6. amend 参数解析收窄与严格校验" test_amend_arg_parsing
run_test "7. 强杀 worker 后 wait 恢复状态并允许 resume" test_kill_worker_recovery
run_test "8. worker 收件箱锁失败直接退出后 wait 恢复并允许 resume" test_worker_lock_failure_recovery
run_test "9. inbox.processing 回写失败保留源文件并返回非 0" test_restore_processing_inbox_failure
run_test "10. 同一任务并发两次 start 互斥保护" test_concurrent_start_mutex
run_test "11. 同一任务 start 与 resume 并发互斥保护" test_concurrent_start_and_resume_mutex
run_test "12. 过期清理锁回收与未过期清理锁保护" test_stale_cleanup_lock_recovery

echo "总计：PASS=$PASS_COUNT FAIL=$FAIL_COUNT"
[ "$FAIL_COUNT" -eq 0 ]
