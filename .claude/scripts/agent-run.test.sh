#!/usr/bin/env bash
# agent-run.sh / agent-run.new.sh 自动化 mock 测试（不调用任何真实外部 CLI 或 API）

set -u

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(git -C "$SCRIPT_DIR" rev-parse --show-toplevel)"
default_target="$SCRIPT_DIR/agent-run.sh"
[ -f "$SCRIPT_DIR/agent-run.new.sh" ] && default_target="$SCRIPT_DIR/agent-run.new.sh"
TARGET_SCRIPT="${AGENT_RUN_SCRIPT:-$default_target}"
case "$TARGET_SCRIPT" in
  /*|[A-Za-z]:/*|[A-Za-z]:\\*) ;;
  *) TARGET_SCRIPT="$ROOT/$TARGET_SCRIPT" ;;
esac

if [ ! -f "$TARGET_SCRIPT" ]; then
  echo "被测脚本不存在：$TARGET_SCRIPT" >&2
  exit 2
fi

echo "被测脚本：$TARGET_SCRIPT"

TMP_ROOT="$(mktemp -d)"
MOCK_BIN="$TMP_ROOT/bin"
MOCK_HOME="$TMP_ROOT/home"
MOCK_REPO="$TMP_ROOT/中文 测试仓库"
MOCK_STATE="$TMP_ROOT/state"
mkdir -p "$MOCK_BIN" "$MOCK_HOME/.commandcode" "$MOCK_REPO" "$MOCK_STATE"

PASS_COUNT=0
FAIL_COUNT=0

cleanup() {
  # 清理测试中可能遗留的后台进程与只读文件
  chmod 644 "$MOCK_HOME/.commandcode/config.json" 2>/dev/null || true
  for f in "$MOCK_REPO"/.claude/agent-runs/*/pid "$MOCK_REPO"/.claude/agent-runs/*/worker-pid; do
    [ -f "$f" ] || continue
    local p winp
    p="$(tr -d '\r\n' < "$f" 2>/dev/null || true)"
    if [ -n "$p" ]; then
      if [ -r "/proc/$p/winpid" ] && command -v taskkill >/dev/null 2>&1; then
        winp="$(tr -d '\r\n' < "/proc/$p/winpid" 2>/dev/null || true)"
        [ -n "$winp" ] && taskkill //F //T //PID "$winp" >/dev/null 2>&1 || true
      fi
      kill -9 "$p" 2>/dev/null || true
    fi
  done
  rm -rf "$TMP_ROOT"
}
trap cleanup EXIT INT TERM

pass() {
  PASS_COUNT=$((PASS_COUNT + 1))
  echo "PASS: $1"
}

fail() {
  FAIL_COUNT=$((FAIL_COUNT + 1))
  echo "FAIL: $1 — $2" >&2
}

assert_eq() {
  local label="$1" expected="$2" actual="$3"
  if [ "$expected" = "$actual" ]; then
    pass "$label"
  else
    fail "$label" "期望 '$expected'，实际 '$actual'"
  fi
}

assert_contains() {
  local label="$1" needle="$2" haystack="$3"
  if printf '%s' "$haystack" | grep -Fq -- "$needle"; then
    pass "$label"
  else
    fail "$label" "未包含 '$needle'；实际输出：$haystack"
  fi
}

# 初始化带中文文件名和空格的独立临时 git 仓库，避免污染主仓库
git -C "$MOCK_REPO" init -q
git -C "$MOCK_REPO" config user.email "test@example.com"
git -C "$MOCK_REPO" config user.name "Test"
printf 'hello\n' > "$MOCK_REPO/readme.txt"
printf '内容\n' > "$MOCK_REPO/中文 文件.txt"
git -C "$MOCK_REPO" add .
git -C "$MOCK_REPO" commit -q -m "init"

# 创建统一桩 CLI 生成器
make_stub() {
  local name="$1"
  cat > "$MOCK_BIN/$name" <<'EOF'
#!/usr/bin/env bash
set -u
tool_name="$(basename "$0")"
state_dir="${MOCK_STATE_DIR:?}"
count_file="$state_dir/${tool_name}.count"
n=1
if [ -f "$count_file" ]; then
  n=$(( $(cat "$count_file") + 1 ))
fi
echo "$n" > "$count_file"
printf '%s\n' "$@" > "$state_dir/${tool_name}.${n}.args"
cat > "$state_dir/${tool_name}.${n}.stdin"

mode="${MOCK_MODE:-ok}"
if [ "$tool_name" = "commandcode" ] && [ -n "${HOME:-}" ]; then
  mkdir -p "$HOME/.commandcode"
  node -e '
    const fs = require("fs"), path = require("path");
    const cfgPath = path.join(process.argv[1], ".commandcode", "config.json");
    const seenFile = process.env.MOCK_CC_SEEN_FILE || "";
    let c = {};
    try { c = JSON.parse(fs.readFileSync(cfgPath, "utf8")); } catch (e) {}
    c.reasoningEffort = c.reasoningEffort || {};
    const args = process.argv.slice(2);
    const mi = args.indexOf("-m");
    const ei = args.indexOf("--effort");
    if (seenFile && mi >= 0) {
      const prev = c.reasoningEffort[args[mi + 1]];
      fs.writeFileSync(seenFile, prev ? String(prev) : "__MISSING__", "utf8");
    }
    if (mi >= 0 && ei >= 0) c.reasoningEffort[args[mi + 1]] = args[ei + 1];
    fs.writeFileSync(cfgPath, JSON.stringify(c, null, 2) + "\n", "utf8");
  ' "$HOME" "$@"
  if [ "$mode" = "cc_readonly_after" ] || [ "$mode" = "cc_readonly_exit1" ]; then
    chmod 444 "$HOME/.commandcode/config.json"
  fi
fi
if [ -n "${MOCK_SLEEP:-}" ]; then
  sleep "$MOCK_SLEEP"
fi

case "$mode" in
  ok|cc_readonly_after)
    echo "stub $tool_name ok"
    exit 0
    ;;
  empty_ok)
    printf '   \n\t\n'
    exit 0
    ;;
  cc_readonly_exit1)
    echo "stub commandcode failed" >&2
    exit 1
    ;;
  quota_err)
    echo "${MOCK_ERR_MSG:-Error: usage_limit_reached (429)}" >&2
    exit 1
    ;;
  quota_empty_ok)
    echo "RESOURCE_EXHAUSTED (code 429): quota reached" >&2
    exit 0
    ;;
  ok_mentions_quota)
    echo "审查结论：修复了 429 限流与额度校验逻辑，可以合并。"
    exit 0
    ;;
  modify_file)
    printf 'changed\n' >> "$PWD/中文 文件.txt"
    printf 'new file\n' > "$PWD/added_by_tool.txt"
    echo "审查完成（测试意外修改）"
    exit 0
    ;;
  modify_same_size_mtime)
    node -e '
      const fs = require("fs");
      const p = process.argv[1];
      const st = fs.statSync(p);
      const orig = fs.readFileSync(p, "utf8");
      const next = orig.replace("hello", "world");
      if (Buffer.byteLength(orig) !== Buffer.byteLength(next)) process.exit(1);
      fs.writeFileSync(p, next, "utf8");
      fs.utimesSync(p, st.atime, st.mtime);
    ' "$PWD/readme.txt"
    echo "审查完成（同大小同mtime修改）"
    exit 0
    ;;
  sleep_forever)
    sleep 60
    exit 0
    ;;
  ignore_term)
    trap '' TERM INT HUP
    while true; do
      sleep 1
    done
    ;;
  delayed_term)
    trap 'sleep 2; echo "delayed exit ok"; exit 0' TERM
    while true; do
      sleep 0.2
    done
    ;;
  *)
    echo "unexpected error" >&2
    exit 2
    ;;
esac
EOF
  chmod +x "$MOCK_BIN/$name"
}

for cli in qoderclicn codebuddy commandcode pi agy; do
  make_stub "$cli"
done

export PATH="$MOCK_BIN:$PATH"
export HOME="$MOCK_HOME"
export MOCK_STATE_DIR="$MOCK_STATE"
export AGENT_RUN_WAIT_SECONDS=20
export AGENT_RUN_POLL_INTERVAL=1
export AGENT_RUN_MAX_SECONDS=60

run_in_repo() {
  (cd "$MOCK_REPO" && bash "$TARGET_SCRIPT" "$@")
}

prep_prompt() {
  local id="$1" text="${2:-请执行测试任务}"
  mkdir -p "$MOCK_REPO/.claude/agent-runs/$id"
  printf '%s\n' "$text" > "$MOCK_REPO/.claude/agent-runs/$id/prompt.md"
}

# 1. 语法检查
if bash -n "$TARGET_SCRIPT"; then
  pass "语法检查 bash -n"
else
  fail "语法检查 bash -n" "退出码非 0"
fi

# 2. 参数与前置校验
out="$(run_in_repo start badtool t1 read-only m1 high 2>&1 || true)"
assert_contains "非法工具名被拒绝" "用法：" "$out"

out="$(run_in_repo start agy ../escape read-only m1 high 2>&1 || true)"
assert_contains "非法任务ID被拒绝" "任务ID只能包含" "$out"

mkdir -p "$MOCK_REPO/.claude/agent-runs/empty-prompt"
: > "$MOCK_REPO/.claude/agent-runs/empty-prompt/prompt.md"
out="$(run_in_repo start agy empty-prompt read-only m1 high 2>&1 || true)"
assert_contains "空 prompt.md 被拒绝" "指令文件为空" "$out"

# 3. 各工具参数传递与正常完成
prep_prompt "t-qoder" "Qoder 中文指令"
out="$(run_in_repo start qoder t-qoder read-only Qwen4-Max-Preview xhigh)"
assert_eq "qoder start" "STARTED t-qoder" "$out"
out="$(run_in_repo wait t-qoder)"
assert_eq "qoder wait" "DONE 0" "$out"
args_q="$(cat "$MOCK_STATE/qoderclicn.1.args")"
assert_contains "qoder disallowed Edit" "Edit" "$args_q"
expected_q_root="$MOCK_REPO"
command -v cygpath >/dev/null 2>&1 && expected_q_root="$(cygpath -m "$MOCK_REPO")"
assert_contains "qoder -w 参数传递" "$expected_q_root" "$(tr '\\' '/' <<< "$args_q")"

prep_prompt "t-cb" "CodeBuddy 指令"
run_in_repo start codebuddy t-cb read-only hy4flash-free max >/dev/null
out="$(run_in_repo wait t-cb)"
assert_eq "codebuddy read-only wait" "DONE 0" "$out"
args_cb="$(cat "$MOCK_STATE/codebuddy.1.args")"
assert_contains "codebuddy --tools 白名单" "Read,Glob,Grep,Bash,PowerShell" "$args_cb"
assert_contains "codebuddy --no-session-persistence" "--no-session-persistence" "$args_cb"

prep_prompt "t-pi" "pi 指令"
run_in_repo start pi t-pi read-only subapi-opendesign/deepseek-v4.1-flash-eco high >/dev/null
out="$(run_in_repo wait t-pi)"
assert_eq "pi read-only wait" "DONE 0" "$out"
args_pi="$(cat "$MOCK_STATE/pi.1.args")"
assert_contains "pi --exclude-tools" "edit,write" "$args_pi"

prep_prompt "t-agy" "agy 指令"
run_in_repo start agy t-agy read-only gemini-4-neon-low low >/dev/null
out="$(run_in_repo wait t-agy)"
assert_eq "agy read-only wait" "DONE 0" "$out"
args_agy="$(cat "$MOCK_STATE/agy.1.args")"
assert_contains "agy --mode plan" "plan" "$args_agy"
if printf '%s\n' "$args_agy" | grep -qx -- "-p"; then
  fail "agy 不传 -p" "参数中意外包含 -p"
else
  pass "agy 不传 -p"
fi

# 4. 非 agy 工具退出码 0 但无输出也应判 DONE 3
prep_prompt "t-cb-empty" "empty test"
MOCK_MODE=empty_ok run_in_repo start codebuddy t-cb-empty workspace-write hy4std max >/dev/null
out="$(run_in_repo wait t-cb-empty)"
assert_eq "codebuddy 空输出判 DONE 3" "DONE 3" "$out"
assert_contains "codebuddy 空输出写 log" "codebuddy 无输出，视为运行失败" "$(cat "$MOCK_REPO/.claude/agent-runs/t-cb-empty/log.txt")"

# 5. QUOTA 检测与防误判
prep_prompt "t-quota-1" "quota err"
MOCK_MODE=quota_err run_in_repo start pi t-quota-1 workspace-write m1 high >/dev/null
out="$(run_in_repo wait t-quota-1)"
assert_eq "quota 错误匹配 usage_limit" "QUOTA pi" "$out"

prep_prompt "t-quota-2" "quota empty 0"
MOCK_MODE=quota_empty_ok run_in_repo start agy t-quota-2 workspace-write m1 high >/dev/null
out="$(run_in_repo wait t-quota-2)"
assert_eq "退出 0 但空输出+quota 日志判 QUOTA" "QUOTA agy" "$out"

prep_prompt "t-quota-false" "normal text with 429"
MOCK_MODE=ok_mentions_quota run_in_repo start agy t-quota-false read-only m1 high >/dev/null
out="$(run_in_repo wait t-quota-false)"
assert_eq "正常回复包含 429/额度 不误判 QUOTA" "DONE 0" "$out"

# 6. read-only 变更记录 modified-files 与保留 result.md
prep_prompt "t-mod" "modify test"
MOCK_MODE=modify_file run_in_repo start qoder t-mod read-only m1 high >/dev/null
out="$(run_in_repo wait t-mod)"
assert_eq "read-only 检测到修改返回 MODIFIED 0" "MODIFIED 0" "$out"
mod_list="$(cat "$MOCK_REPO/.claude/agent-runs/t-mod/modified-files")"
assert_contains "modified-files 记录中文文件 M" $'M\t中文 文件.txt' "$mod_list"
assert_contains "modified-files 记录新增文件 A" $'A\tadded_by_tool.txt' "$mod_list"
assert_contains "MODIFIED 时保留 result.md" "审查完成" "$(cat "$MOCK_REPO/.claude/agent-runs/t-mod/result.md")"
git -C "$MOCK_REPO" checkout -- "中文 文件.txt"
rm -f "$MOCK_REPO/added_by_tool.txt"

# 7. Command Code 并发 config.json 保护与还原
cat > "$MOCK_HOME/.commandcode/config.json" <<'EOF'
{
  "reasoningEffort": {
    "deepseek/deepseek-v4.1-flash-fast": "low"
  }
}
EOF
prep_prompt "t-cc-1" "cc 1"
prep_prompt "t-cc-2" "cc 2"
MOCK_SLEEP=3 run_in_repo start commandcode t-cc-1 workspace-write deepseek/deepseek-v4.1-flash-fast high >/dev/null
MOCK_SLEEP=8 run_in_repo start commandcode t-cc-2 workspace-write deepseek/deepseek-v4.1-flash-fast medium >/dev/null
out1="$(run_in_repo wait t-cc-1)"
assert_eq "cc 并发任务 1 完成" "DONE 0" "$out1"
# 任务 2 仍在运行时，config.json 不应提前还原成 low
mid_val="$(node -e 'const c=JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")); process.stdout.write(c.reasoningEffort["deepseek/deepseek-v4.1-flash-fast"]||"");' "$(cygpath -m "$MOCK_HOME/.commandcode/config.json" 2>/dev/null || echo "$MOCK_HOME/.commandcode/config.json")")"
assert_eq "cc 并发不提前还原（保持任务 2 的 medium）" "medium" "$mid_val"
out2="$(run_in_repo wait t-cc-2)"
assert_eq "cc 并发任务 2 完成" "DONE 0" "$out2"
final_val="$(node -e 'const c=JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")); process.stdout.write(c.reasoningEffort["deepseek/deepseek-v4.1-flash-fast"]||"");' "$(cygpath -m "$MOCK_HOME/.commandcode/config.json" 2>/dev/null || echo "$MOCK_HOME/.commandcode/config.json")")"
assert_eq "cc 并发全部结束后还原原值 low" "low" "$final_val"

# 8. 超时 TIMEOUT 清理与还原
prep_prompt "t-timeout" "sleep forever"
MOCK_MODE=sleep_forever run_in_repo start commandcode t-timeout workspace-write deepseek/deepseek-v4.1-flash-fast max >/dev/null
out="$(AGENT_RUN_MAX_SECONDS=1 AGENT_RUN_WAIT_SECONDS=5 AGENT_RUN_POLL_INTERVAL=1 run_in_repo wait t-timeout)"
assert_eq "超时返回 TIMEOUT" "TIMEOUT" "$out"
final_val="$(node -e 'const c=JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")); process.stdout.write(c.reasoningEffort["deepseek/deepseek-v4.1-flash-fast"]||"");' "$(cygpath -m "$MOCK_HOME/.commandcode/config.json" 2>/dev/null || echo "$MOCK_HOME/.commandcode/config.json")")"
assert_eq "超时后仍还原 Command Code effort" "low" "$final_val"

# 9. WAIT_SECONDS < POLL_INTERVAL 立即返回 RUNNING，且重复 start 被拒绝
prep_prompt "t-running" "slow"
MOCK_MODE=sleep_forever run_in_repo start agy t-running workspace-write m1 high >/dev/null
out="$(AGENT_RUN_WAIT_SECONDS=1 AGENT_RUN_POLL_INTERVAL=5 run_in_repo wait t-running)"
assert_eq "短 wait 返回 RUNNING" "RUNNING" "$out"
dup_out="$(run_in_repo start agy t-running workspace-write m1 high 2>&1 || true)"
assert_contains "运行中重复 start 被拒绝" "任务仍在运行" "$dup_out"

# 10. 强杀 worker 进程后 wait 快速检测失败，且允许重新 start
wpid="$(tr -d '\r\n' < "$MOCK_REPO/.claude/agent-runs/t-running/worker-pid")"
pid="$(tr -d '\r\n' < "$MOCK_REPO/.claude/agent-runs/t-running/pid")"
if [ -r "/proc/$wpid/winpid" ]; then
  taskkill //F //PID "$(tr -d '\r\n' < "/proc/$wpid/winpid")" >/dev/null 2>&1 || true
fi
kill -9 "$wpid" 2>/dev/null || true
if [ -r "/proc/$pid/winpid" ]; then
  taskkill //F //PID "$(tr -d '\r\n' < "/proc/$pid/winpid")" >/dev/null 2>&1 || true
fi
kill -9 "$pid" 2>/dev/null || true
out="$(AGENT_RUN_WAIT_SECONDS=3 AGENT_RUN_POLL_INTERVAL=1 run_in_repo wait t-running)"
assert_eq "worker 被强杀后 wait 不卡死并返回 DONE 137" "DONE 137" "$out"
out="$(run_in_repo start agy t-running workspace-write m1 high)"
assert_eq "worker 异常退出后同 ID 允许重跑" "STARTED t-running" "$out"
out="$(run_in_repo wait t-running)"
assert_eq "重跑正常完成" "DONE 0" "$out"

# 11. read-only 运行后快照生成失败与快照比较出错均返回明确非 0 状态（DONE 4），区分于 MODIFIED
prep_prompt "t-snap-diff-err" "diff error"
run_in_repo start agy t-snap-diff-err read-only m1 high >/dev/null
# 等运行结束后故意破坏 fp-before 格式，触发 snapshot_diff 报错
waited_s=0
while [ ! -f "$MOCK_REPO/.claude/agent-runs/t-snap-diff-err/status" ] && [ "$waited_s" -lt 30 ]; do
  sleep 0.1
  waited_s=$((waited_s + 1))
done
printf 'corrupt-line-without-tabs\n' > "$MOCK_REPO/.claude/agent-runs/t-snap-diff-err/fp-before"
out="$(run_in_repo wait t-snap-diff-err)"
assert_eq "快照比较出错返回 DONE 4（不返回 DONE 0 或 MODIFIED）" "DONE 4" "$out"
assert_contains "快照比较出错写入 log" "工作区快照对比失败" "$(cat "$MOCK_REPO/.claude/agent-runs/t-snap-diff-err/log.txt")"

prep_prompt "t-snap-write-err" "write error"
run_in_repo start agy t-snap-write-err read-only m1 high >/dev/null
waited_s=0
while [ ! -f "$MOCK_REPO/.claude/agent-runs/t-snap-write-err/status" ] && [ "$waited_s" -lt 30 ]; do
  sleep 0.1
  waited_s=$((waited_s + 1))
done
# 将 fp-after 占位为目录，使运行后 snapshot_write 重命名写入失败
mkdir -p "$MOCK_REPO/.claude/agent-runs/t-snap-write-err/fp-after"
out="$(run_in_repo wait t-snap-write-err)"
assert_eq "运行后快照写入失败返回 DONE 4" "DONE 4" "$out"
assert_contains "运行后快照写入失败写入 log" "生成运行后工作区快照失败" "$(cat "$MOCK_REPO/.claude/agent-runs/t-snap-write-err/log.txt")"

# 12. 内容变化但大小相同且 mtime 被还原的文件仍判为 MODIFIED 0
prep_prompt "t-same-size-mtime" "same size and mtime modify"
MOCK_MODE=modify_same_size_mtime run_in_repo start qoder t-same-size-mtime read-only m1 high >/dev/null
out="$(run_in_repo wait t-same-size-mtime)"
assert_eq "同大小同mtime修改返回 MODIFIED 0" "MODIFIED 0" "$out"
assert_contains "modified-files 检出同大小同mtime修改" $'M\treadme.txt' "$(cat "$MOCK_REPO/.claude/agent-runs/t-same-size-mtime/modified-files")"
git -C "$MOCK_REPO" checkout -- readme.txt

# 13. Command Code：强杀后直接重启先还原再登记；还原写入失败保留原值、写错误状态、拒绝新任务
cat > "$MOCK_HOME/.commandcode/config.json" <<'EOF'
{
  "reasoningEffort": {
    "deepseek/deepseek-v4.1-flash-fast": "low"
  }
}
EOF
prep_prompt "t-cc-kill" "cc kill before wait"
MOCK_MODE=sleep_forever run_in_repo start commandcode t-cc-kill workspace-write deepseek/deepseek-v4.1-flash-fast high >/dev/null
waited_s=0
while [ "$waited_s" -lt 30 ]; do
  cur_v="$(node -e 'const c=JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")); process.stdout.write((c.reasoningEffort||{})["deepseek/deepseek-v4.1-flash-fast"]||"");' "$(cygpath -m "$MOCK_HOME/.commandcode/config.json" 2>/dev/null || echo "$MOCK_HOME/.commandcode/config.json")" 2>/dev/null || true)"
  [ "$cur_v" = "high" ] && [ -f "$MOCK_REPO/.claude/agent-runs/t-cc-kill/pid" ] && break
  sleep 0.1
  waited_s=$((waited_s + 1))
done
wpid="$(tr -d '\r\n' < "$MOCK_REPO/.claude/agent-runs/t-cc-kill/worker-pid")"
pid="$(tr -d '\r\n' < "$MOCK_REPO/.claude/agent-runs/t-cc-kill/pid")"
if [ -r "/proc/$wpid/winpid" ]; then
  taskkill //F //PID "$(tr -d '\r\n' < "/proc/$wpid/winpid")" >/dev/null 2>&1 || true
fi
kill -9 "$wpid" 2>/dev/null || true
if [ -r "/proc/$pid/winpid" ]; then
  taskkill //F //PID "$(tr -d '\r\n' < "/proc/$pid/winpid")" >/dev/null 2>&1 || true
fi
kill -9 "$pid" 2>/dev/null || true
# 不执行 wait，直接用同一模型启动新任务，验证先还原为 low 再登记
prep_prompt "t-cc-restart" "cc restart after kill"
MOCK_CC_SEEN_FILE="$MOCK_STATE/cc_seen_before.txt" run_in_repo start commandcode t-cc-restart workspace-write deepseek/deepseek-v4.1-flash-fast medium >/dev/null
out="$(run_in_repo wait t-cc-restart)"
assert_eq "强杀后直接重启任务完成" "DONE 0" "$out"
assert_eq "新任务启动前已先还原原值 low" "low" "$(cat "$MOCK_STATE/cc_seen_before.txt" 2>/dev/null || true)"
final_val="$(node -e 'const c=JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")); process.stdout.write(c.reasoningEffort["deepseek/deepseek-v4.1-flash-fast"]||"");' "$(cygpath -m "$MOCK_HOME/.commandcode/config.json" 2>/dev/null || echo "$MOCK_HOME/.commandcode/config.json")")"
assert_eq "重启任务结束后仍还原为 low" "low" "$final_val"

# 13b. Command Code 还原写入失败：保留原值文件、写入错误状态、拒绝新任务并说明原因
cc_key="$(printf '%s' "deepseek/deepseek-v4.1-flash-fast" | od -An -tx1 | tr -d ' \n')"
cc_orig="$MOCK_HOME/.commandcode/.agent-run-cc-orig/$cc_key"
cc_err="$MOCK_HOME/.commandcode/.agent-run-cc-errors/$cc_key"
prep_prompt "t-cc-restore-fail" "cc restore write fail"
MOCK_MODE=cc_readonly_after run_in_repo start commandcode t-cc-restore-fail workspace-write deepseek/deepseek-v4.1-flash-fast high >/dev/null
out="$(run_in_repo wait t-cc-restore-fail)"
assert_eq "还原写入失败时 wait 返回 DONE 5" "DONE 5" "$out"
assert_contains "还原写入失败写入 log" "还原 Command Code" "$(cat "$MOCK_REPO/.claude/agent-runs/t-cc-restore-fail/log.txt")"
if [ -f "$cc_orig" ]; then
  assert_eq "还原失败时保留原值文件 low" "low" "$(cat "$cc_orig")"
else
  fail "还原失败时保留原值文件" "原值文件丢失：$cc_orig"
fi
if [ -f "$cc_err" ]; then
  pass "还原失败时写入错误状态文件"
else
  fail "还原失败时写入错误状态文件" "缺少错误状态文件：$cc_err"
fi
prep_prompt "t-cc-blocked" "cc blocked by error state"
rc=0
block_err="$(run_in_repo start commandcode t-cc-blocked workspace-write deepseek/deepseek-v4.1-flash-fast medium 2>&1)" || rc=$?
if [ "$rc" -ne 0 ]; then
  pass "存在未清除还原错误时拒绝新任务登记"
else
  fail "存在未清除还原错误时拒绝新任务登记" "意外允许启动：$block_err"
fi
assert_contains "拒绝新任务时说明原因" "未清除的还原错误" "$block_err"
if [ ! -f "$MOCK_REPO/.claude/agent-runs/t-cc-blocked/started" ]; then
  pass "被拒绝的新任务未初始化 started"
else
  fail "被拒绝的新任务未初始化 started" "不应写入 started"
fi
chmod 644 "$MOCK_HOME/.commandcode/config.json"
rm -f "$cc_err"
out="$(run_in_repo start commandcode t-cc-blocked workspace-write deepseek/deepseek-v4.1-flash-fast medium)"
assert_eq "修复权限并清除错误状态后允许启动" "STARTED t-cc-blocked" "$out"
out="$(run_in_repo wait t-cc-blocked)"
assert_eq "恢复后任务正常完成" "DONE 0" "$out"
final_val="$(node -e 'const c=JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")); process.stdout.write(c.reasoningEffort["deepseek/deepseek-v4.1-flash-fast"]||"");' "$(cygpath -m "$MOCK_HOME/.commandcode/config.json" 2>/dev/null || echo "$MOCK_HOME/.commandcode/config.json")")"
assert_eq "恢复后任务结束还原原值 low" "low" "$final_val"

# 14. 同 ID 并发 start 互斥：只能有一个成功，其余明确报错，且不破坏已登记 worker
prep_prompt "t-conc" "concurrent start"
before_agy_count="$(cat "$MOCK_STATE/agy.count" 2>/dev/null || echo 0)"
conc_pids=()
for i in 1 2 3 4 5; do
  (
    rc=0
    out="$(MOCK_SLEEP=25 AGENT_RUN_MAX_SECONDS=60 run_in_repo start agy t-conc read-only m1 high 2>"$TMP_ROOT/conc-$i.err")" || rc=$?
    printf '%s\n' "$out" > "$TMP_ROOT/conc-$i.out"
    printf '%s\n' "$rc" > "$TMP_ROOT/conc-$i.rc"
  ) &
  conc_pids+=("$!")
done
for p in "${conc_pids[@]}"; do
  wait "$p"
done
succ_n=0
fail_n=0
bad_fail_n=0
for i in 1 2 3 4 5; do
  rc_i="$(cat "$TMP_ROOT/conc-$i.rc")"
  out_i="$(cat "$TMP_ROOT/conc-$i.out")"
  err_i="$(cat "$TMP_ROOT/conc-$i.err")"
  if [ "$rc_i" -eq 0 ] && [ "$out_i" = "STARTED t-conc" ]; then
    succ_n=$((succ_n + 1))
  elif [ "$rc_i" -ne 0 ] && printf '%s' "$err_i" | grep -Eq '任务仍在运行|获取锁超时'; then
    fail_n=$((fail_n + 1))
  else
    bad_fail_n=$((bad_fail_n + 1))
    echo "并发异常结果 #$i: rc=$rc_i out='$out_i' err='$err_i'" >&2
  fi
done
assert_eq "同 ID 并发 start 仅 1 个成功" "1" "$succ_n"
assert_eq "同 ID 并发 start 其余 4 个明确报错" "4" "$fail_n"
assert_eq "同 ID 并发 start 无未预期异常" "0" "$bad_fail_n"
out="$(AGENT_RUN_MAX_SECONDS=60 AGENT_RUN_WAIT_SECONDS=40 run_in_repo wait t-conc)"
assert_eq "并发胜出 worker 正常运行至 DONE 0" "DONE 0" "$out"
after_agy_count="$(cat "$MOCK_STATE/agy.count" 2>/dev/null || echo 0)"
assert_eq "并发 start 只启动 1 次底层 CLI" "$((before_agy_count + 1))" "$after_agy_count"

# 15. 超时清理确认进程退出：15a 终止失败（桩使进程不退出），15b 延迟退出（桩延迟数秒后退出）
MOCK_KILL_BIN="$TMP_ROOT/mock-kill-bin"
mkdir -p "$MOCK_KILL_BIN"
cat > "$MOCK_KILL_BIN/taskkill" <<'EOF'
#!/usr/bin/env bash
if [ "${MOCK_TASKKILL_MODE:-fail}" = "noop" ]; then
  exit 0
fi
exit 1
EOF
chmod +x "$MOCK_KILL_BIN/taskkill"

# 15a. 终止失败：报告 CLEANUP_FAILED 并锁定任务 ID 阻止复用，直到确认无残留进程
prep_prompt "t-cleanup-fail" "ignore term"
MOCK_MODE=ignore_term run_in_repo start agy t-cleanup-fail read-only m1 high >/dev/null
waited_s=0
while [ ! -f "$MOCK_REPO/.claude/agent-runs/t-cleanup-fail/pid" ] && [ "$waited_s" -lt 30 ]; do
  sleep 0.1
  waited_s=$((waited_s + 1))
done
sleep 0.3
out="$(PATH="$MOCK_KILL_BIN:$PATH" MOCK_TASKKILL_MODE=fail AGENT_RUN_MAX_SECONDS=1 AGENT_RUN_WAIT_SECONDS=5 AGENT_RUN_POLL_INTERVAL=1 AGENT_RUN_CLEANUP_TRIES=8 run_in_repo wait t-cleanup-fail)"
assert_eq "超时无法确认退出时输出 CLEANUP_FAILED" "CLEANUP_FAILED" "$out"
if [ -f "$MOCK_REPO/.claude/agent-runs/t-cleanup-fail/cleanup-failed" ] && [ ! -f "$MOCK_REPO/.claude/agent-runs/t-cleanup-fail/status" ]; then
  pass "清理失败时写入 cleanup-failed 且未写 status"
else
  fail "清理失败时写入 cleanup-failed 且未写 status" "status 或 cleanup-failed 状态不符合预期"
fi
rc=0
reuse_err="$(run_in_repo start agy t-cleanup-fail read-only m1 high 2>&1)" || rc=$?
if [ "$rc" -ne 0 ]; then
  pass "清理失败期间阻止同 ID 复用"
else
  fail "清理失败期间阻止同 ID 复用" "意外允许复用：$reuse_err"
fi
assert_contains "阻止复用时说明残留进程原因" "禁止复用任务ID" "$reuse_err"
# 现在使用真实权限强制清理残留进程，验证之后 wait 转为 TIMEOUT 且允许复用
pid_cf="$(tr -d '\r\n' < "$MOCK_REPO/.claude/agent-runs/t-cleanup-fail/pid" 2>/dev/null || true)"
wpid_cf="$(tr -d '\r\n' < "$MOCK_REPO/.claude/agent-runs/t-cleanup-fail/worker-pid" 2>/dev/null || true)"
for p_cf in "$pid_cf" "$wpid_cf"; do
  [ -n "$p_cf" ] || continue
  if [ -r "/proc/$p_cf/winpid" ] && command -v taskkill >/dev/null 2>&1; then
    taskkill //F //T //PID "$(tr -d '\r\n' < "/proc/$p_cf/winpid")" >/dev/null 2>&1 || true
  fi
  kill -9 "$p_cf" 2>/dev/null || true
done
out="$(AGENT_RUN_WAIT_SECONDS=5 AGENT_RUN_POLL_INTERVAL=1 AGENT_RUN_CLEANUP_TRIES=10 run_in_repo wait t-cleanup-fail)"
assert_eq "确认残留进程退出后 wait 转为 TIMEOUT" "TIMEOUT" "$out"
out="$(run_in_repo start agy t-cleanup-fail read-only m1 high)"
assert_eq "确认无残留进程后允许复用任务 ID" "STARTED t-cleanup-fail" "$out"
out="$(run_in_repo wait t-cleanup-fail)"
assert_eq "复用后任务正常运行完成" "DONE 0" "$out"

# 15b. 延迟退出：桩收到 TERM 后延迟 2 秒退出，wait 等待其退出后才返回 TIMEOUT
prep_prompt "t-delayed-exit" "delayed term"
MOCK_MODE=delayed_term run_in_repo start agy t-delayed-exit read-only m1 high >/dev/null
waited_s=0
while [ ! -f "$MOCK_REPO/.claude/agent-runs/t-delayed-exit/pid" ] && [ "$waited_s" -lt 30 ]; do
  sleep 0.1
  waited_s=$((waited_s + 1))
done
sleep 0.3
t_start="$(date +%s)"
out="$(PATH="$MOCK_KILL_BIN:$PATH" MOCK_TASKKILL_MODE=noop AGENT_RUN_MAX_SECONDS=1 AGENT_RUN_WAIT_SECONDS=10 AGENT_RUN_POLL_INTERVAL=1 AGENT_RUN_CLEANUP_TRIES=50 run_in_repo wait t-delayed-exit)"
t_end="$(date +%s)"
assert_eq "延迟退出后正常返回 TIMEOUT" "TIMEOUT" "$out"
elapsed=$((t_end - t_start))
if [ "$elapsed" -ge 2 ]; then
  pass "wait 等待延迟退出的进程结束（耗时 ${elapsed}s）"
else
  fail "wait 等待延迟退出的进程结束" "耗时过短：${elapsed}s"
fi
d_pid="$(tr -d '\r\n' < "$MOCK_REPO/.claude/agent-runs/t-delayed-exit/pid" 2>/dev/null || true)"
d_wpid="$(tr -d '\r\n' < "$MOCK_REPO/.claude/agent-runs/t-delayed-exit/worker-pid" 2>/dev/null || true)"
if { [ -z "$d_pid" ] || ! kill -0 "$d_pid" 2>/dev/null; } && { [ -z "$d_wpid" ] || ! kill -0 "$d_wpid" 2>/dev/null; }; then
  pass "TIMEOUT 返回时 worker 与子进程均已退出"
else
  fail "TIMEOUT 返回时 worker 与子进程均已退出" "仍有进程存活（wpid=$d_wpid pid=$d_pid）"
fi

# 16. Windows 进程辅助函数：PID 经环境变量传给 PowerShell，真实 Windows 进程应被识别，子进程应被枚举
win_helpers="$TMP_ROOT/win-helpers.sh"
awk '/^(collect_win_tree|any_winpid_alive)\(\) \{/{p=1} p{print} p && /^\}/{p=0}' "$TARGET_SCRIPT" > "$win_helpers"
cmd.exe //c "ping -n 30 127.0.0.1 > nul" &
win_bg_pid=$!
sleep 1
win_root="$(tr -d '\r\n' < "/proc/$win_bg_pid/winpid")"
live_ok="$(source "$win_helpers"; any_winpid_alive "$win_root" && echo yes || echo no)"
assert_eq "any_winpid_alive 识别存活的 Windows 进程" "yes" "$live_ok"
tree_n="$(source "$win_helpers"; collect_win_tree "$win_root" | grep -c '^[0-9]')"
if [ "$tree_n" -ge 2 ]; then
  pass "collect_win_tree 枚举到子进程（共 $tree_n 个 PID）"
else
  fail "collect_win_tree 枚举到子进程" "仅得到 $tree_n 个 PID"
fi
taskkill //F //T //PID "$win_root" >/dev/null 2>&1 || true
wait "$win_bg_pid" 2>/dev/null || true
dead_ok="$(source "$win_helpers"; any_winpid_alive "$win_root" && echo yes || echo no)"
assert_eq "进程结束后 any_winpid_alive 返回不存活" "no" "$dead_ok"

# 17. 锁残留：死亡持有者留下的任务锁与过期的清理锁不阻止同 ID 启动
prep_prompt "t-stale-lock" "stale lock"
stale_lock="$MOCK_REPO/.claude/agent-runs/.locks/t-stale-lock.lock"
mkdir -p "$stale_lock"
printf '999999\n' > "$stale_lock/pid"
mkdir -p "$stale_lock.cleanup"
touch -d '2 hours ago' "$stale_lock.cleanup"
out="$(run_in_repo start agy t-stale-lock read-only m1 high)"
assert_eq "死亡持有者的任务锁与过期清理锁回收后允许启动" "STARTED t-stale-lock" "$out"
out="$(run_in_repo wait t-stale-lock)"
assert_eq "回收锁后任务正常完成" "DONE 0" "$out"

# 18. Command Code 启动被拒绝（存在未清除的还原错误）时，不清除该 ID 上一次的结果
prep_prompt "t-cc-keep" "keep result"
run_in_repo start commandcode t-cc-keep workspace-write deepseek/deepseek-v4.1-flash-fast high >/dev/null
out="$(run_in_repo wait t-cc-keep)"
assert_eq "保留结果测试：首次运行完成" "DONE 0" "$out"
printf 'injected restore error\n' > "$cc_err"
rc=0
run_in_repo start commandcode t-cc-keep workspace-write deepseek/deepseek-v4.1-flash-fast medium >/dev/null 2>&1 || rc=$?
if [ "$rc" -ne 0 ]; then
  pass "存在还原错误时同 ID 重启被拒绝"
else
  fail "存在还原错误时同 ID 重启被拒绝" "意外允许启动"
fi
out="$(run_in_repo wait t-cc-keep)"
assert_eq "被拒绝的重启不清除上一次结果（仍为 DONE 0）" "DONE 0" "$out"
assert_contains "上一次结果的 result.md 保留" "stub commandcode ok" "$(cat "$MOCK_REPO/.claude/agent-runs/t-cc-keep/result.md")"
rm -f "$cc_err"

# 19. 超时清理中 Command Code 配置还原失败：返回 DONE 5 而非 TIMEOUT；修复后再次启动先还原原值
prep_prompt "t-cc-timeout-restore" "timeout restore fail"
MOCK_MODE=sleep_forever run_in_repo start commandcode t-cc-timeout-restore workspace-write deepseek/deepseek-v4.1-flash-fast high >/dev/null
waited_s=0
while [ "$waited_s" -lt 30 ]; do
  cur_v="$(node -e 'const c=JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")); process.stdout.write((c.reasoningEffort||{})["deepseek/deepseek-v4.1-flash-fast"]||"");' "$(cygpath -m "$MOCK_HOME/.commandcode/config.json" 2>/dev/null || echo "$MOCK_HOME/.commandcode/config.json")" 2>/dev/null || true)"
  [ "$cur_v" = "high" ] && break
  sleep 0.1
  waited_s=$((waited_s + 1))
done
chmod 444 "$MOCK_HOME/.commandcode/config.json"
out="$(AGENT_RUN_MAX_SECONDS=1 AGENT_RUN_WAIT_SECONDS=5 AGENT_RUN_POLL_INTERVAL=1 run_in_repo wait t-cc-timeout-restore)"
assert_eq "超时清理中还原失败返回 DONE 5" "DONE 5" "$out"
assert_contains "超时还原失败写入 log" "还原 Command Code" "$(cat "$MOCK_REPO/.claude/agent-runs/t-cc-timeout-restore/log.txt")"
chmod 644 "$MOCK_HOME/.commandcode/config.json"
rm -f "$cc_err"
out="$(run_in_repo start commandcode t-cc-timeout-restore workspace-write deepseek/deepseek-v4.1-flash-fast medium)"
assert_eq "修复后再次启动允许启动" "STARTED t-cc-timeout-restore" "$out"
out="$(run_in_repo wait t-cc-timeout-restore)"
assert_eq "修复后任务正常完成" "DONE 0" "$out"
final_val="$(node -e 'const c=JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")); process.stdout.write(c.reasoningEffort["deepseek/deepseek-v4.1-flash-fast"]||"");' "$(cygpath -m "$MOCK_HOME/.commandcode/config.json" 2>/dev/null || echo "$MOCK_HOME/.commandcode/config.json")")"
assert_eq "修复后再次启动先还原原值并结束还原为 low" "low" "$final_val"

# 20. 工具非 0 退出且 Command Code 配置还原失败：仍返回 DONE 5
prep_prompt "t-cc-exit1" "exit1 restore fail"
MOCK_MODE=cc_readonly_exit1 run_in_repo start commandcode t-cc-exit1 workspace-write deepseek/deepseek-v4.1-flash-fast high >/dev/null
out="$(run_in_repo wait t-cc-exit1)"
assert_eq "工具失败且还原失败时返回 DONE 5" "DONE 5" "$out"
chmod 644 "$MOCK_HOME/.commandcode/config.json"
rm -f "$cc_err"
prep_prompt "t-cc-exit1-clean" "clean up original"
run_in_repo start commandcode t-cc-exit1-clean workspace-write deepseek/deepseek-v4.1-flash-fast medium >/dev/null
out="$(run_in_repo wait t-cc-exit1-clean)"
assert_eq "清理后任务正常完成" "DONE 0" "$out"
final_val="$(node -e 'const c=JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")); process.stdout.write(c.reasoningEffort["deepseek/deepseek-v4.1-flash-fast"]||"");' "$(cygpath -m "$MOCK_HOME/.commandcode/config.json" 2>/dev/null || echo "$MOCK_HOME/.commandcode/config.json")")"
assert_eq "清理后仍还原为 low" "low" "$final_val"

echo "总结：PASS=$PASS_COUNT FAIL=$FAIL_COUNT"
[ "$FAIL_COUNT" -eq 0 ]
