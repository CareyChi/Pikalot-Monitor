#!/usr/bin/env bash
# 调用 Codex 执行任务。模型与 reasoning effort 由调用方传入，脚本内不设默认值。
#
# 用法：
#   bash .claude/scripts/codex-run.sh start  <任务ID> <workspace-write|read-only> <模型> <effort>
#   bash .claude/scripts/codex-run.sh resume <任务ID> [补充提示]
#   bash .claude/scripts/codex-run.sh amend  <任务ID|任务目录> <-f <文件>|-|<修正文本>>   （也支持 --amend）
#   bash .claude/scripts/codex-run.sh wait   <任务ID>
#   bash .claude/scripts/codex-run.sh quota
#
# 每个任务的文件都在 .claude/codex-runs/<任务ID>/ 下：
#   prompt.md         发给 Codex 的指令（调用 start 前写好）
#   inbox.md          运行中的同任务口径修正收件箱（必须通过 amend 追加写入）
#   inbox.processing  正在由当前 resume 轮次处理的收件箱快照（处理完删除；失败时回写 inbox.md）
#   result.md         Codex 的最终回复
#   log.txt           完整运行日志
#   status            退出码（全部轮次结束后生成）
#   pid               当前轮次的 Codex 进程号
#   worker-pid        后台 worker 进程号
#   started           启动时间（Unix 秒）
#   timeout           超时标记（超时后生成）
#   session           Codex 会话 ID
#   model、effort、sandbox  start 使用的运行参数（sandbox 仅记录，不传给 codex，见下方说明）
#   add-dir           start 传给 --add-dir 的工作区根目录
#   log-start         当前轮次的日志起始行
#
# start 的四个参数都必填，缺任一个输出用法并以退出码 2 结束。
#
# 无沙箱运行说明：
#   Windows 沙箱（config.toml 的 [windows] sandbox = "elevated"）安装时需要 UAC 提权，无头调用会弹出
#   “codex-windows-sandbox-setup.exe 要更改设备”窗口，拒绝后 codex 报 orchestrator_helper_exit_nonzero，所有命令无法执行。
#   按用户授权，codex 统一以 --dangerously-bypass-approvals-and-sandbox 运行：不沙箱、不审批、完全权限。
#   start 仍接收并记录 workspace-write|read-only（写入 sandbox 文件，resume 与 amend 的参数校验沿用），但不再传给 codex；
#   只读要求由任务单约束，不由沙箱保证。
#
# 收件箱与口径修正机制：
#   codex exec 非交互模式下不支持在一轮执行中途向运行中进程注入消息。
#   运行期间若主智能体发出同一任务的口径修正，外层子智能体必须且只能通过 amend 写入收件箱。
#   脚本在当前轮次以退出码 0 结束且未超时时，检查 inbox.md 是否非空：
#   若非空，原子切分到 inbox.processing 并清空 inbox.md，使用与首轮一致的模型与 effort 执行
#   `codex exec resume <SESSION_ID> -`（无沙箱参数）续跑同一会话；处理成功（退出码 0）后删除 inbox.processing
#   并继续循环检查 inbox.md，直到 inbox.md 为空才写入 status=0 结束。
#   若某轮非 0 退出（如额度耗尽）或超时，已取走的 inbox.processing 会回写到 inbox.md 保留，待恢复后处理。
#   若 amend 调用时任务恰好已以退出码 0 结束，amend 会在写入 inbox.md 后自动唤醒新一轮 resume 处理。
#
# amend 用法示例：
#   bash .claude/scripts/codex-run.sh amend <任务ID> "修正说明"
#   bash .claude/scripts/codex-run.sh amend <任务ID> - <<'EOF'
#   修正内容...
#   EOF
#   bash .claude/scripts/codex-run.sh --amend .claude/codex-runs/<任务ID> -f /path/to/amend.md
#
# wait 每次最多等待 100 秒（CODEX_RUN_WAIT_SECONDS 可覆盖），输出以下之一：
#   RUNNING                                仍在运行，继续调用 wait
#   DONE <退出码>                           运行结束，0 表示成功
#   TIMEOUT                                运行超过 60 分钟（CODEX_RUN_MAX_SECONDS 可覆盖），已终止
#   QUOTA 5h <5h重置时间> <周剩余百分比>      额度耗尽且周额度剩余 >= 10%，等 5h 额度重置后重派
#   QUOTA weekly <周剩余百分比> <周重置时间>  额度耗尽且周额度剩余 < 10%，需切换到其他工具
#   时间为本地时间 YYYY-MM-DD HH:MM；周剩余百分比 = 100 - 周已用百分比（已用向上取整），
#   形如 55%。取不到额度数据时输出 QUOTA 5h UNKNOWN UNKNOWN。
#   额度耗尽判定：Codex 非 0 退出，且本次运行日志最后 50 行匹配 QUOTA_PATTERN，
#   或当前额度中尚未到重置时间的窗口已用 >= 100%。
#
# quota 打印当前额度：
#   5h_used=<n>% 5h_reset=<YYYY-MM-DD HH:MM> weekly_used=<n>% weekly_reset=<YYYY-MM-DD HH:MM>
#   取不到数据时打印 UNKNOWN 并以退出码 1 结束。
#
# 额度数据来源：同目录 codex-quota.cjs 经 `codex app-server` 调用 account/rateLimits/read，
# 与 Codex 交互界面 /status 显示的数据同源，不调用模型。primary 为 5 小时窗口，secondary 为周窗口。

set -u

# 额度类报错的匹配模式（grep -Ei 扩展正则，大小写不敏感），需要补充时在此追加
QUOTA_PATTERN='usage limit|rate limit|rate_limit|quota|\b429\b|too many requests|limit reached|exceeded your'

MAX_SECONDS="${CODEX_RUN_MAX_SECONDS:-3600}"
WAIT_SECONDS="${CODEX_RUN_WAIT_SECONDS:-100}"
POLL_INTERVAL="${CODEX_RUN_POLL_INTERVAL:-5}"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"

usage() {
  echo "用法：$0 start <任务ID> <workspace-write|read-only> <模型> <effort> | resume <任务ID> [补充提示] | amend <任务ID|任务目录> <-f <文件>|-|<修正文本>> | wait <任务ID> | quota" >&2
  exit 2
}

check_id() {
  case "$1" in
    ""|.*|*[!A-Za-z0-9._-]*)
      echo "任务ID只能包含字母、数字、点、下划线和短横线，且不能以点开头：$1" >&2
      exit 2
      ;;
  esac
}

# 解析任务ID或任务目录路径为规范任务ID
resolve_id() {
  local raw="${1%/}"
  case "$raw" in
    "$runs"/*) raw="${raw#"$runs"/}" ;;
    .claude/codex-runs/*) raw="${raw#.claude/codex-runs/}" ;;
    */.claude/codex-runs/*) raw="${raw##*/.claude/codex-runs/}" ;;
  esac
  check_id "$raw"
  printf '%s' "$raw"
}

# 查询当前额度。输出一行：<5h已用> <5h重置秒> <周已用> <周重置秒>；失败时无输出
find_rate_limits() {
  local js="$SCRIPT_DIR/codex-quota.cjs"
  command -v cygpath >/dev/null 2>&1 && js="$(cygpath -m "$js")"
  node "$js" 2>/dev/null
}

# 格式化 Unix 秒为本地时间 YYYY-MM-DD HH:MM
fmt_time() { date -d "@$1" '+%Y-%m-%d %H:%M'; }
# 已用百分比向上取整
ceil_pct() { awk -v u="$1" 'BEGIN { printf "%d", (u == int(u)) ? u : int(u) + 1 }'; }
# 浮点比较：$1 >= $2 时返回 0
ge() { awk -v a="$1" -v b="$2" 'BEGIN { exit !(a >= b) }'; }

# 从日志中提取首次出现的会话 ID
session_from_log() {
  grep -Eo 'session id: [[:xdigit:]]{8}-[[:xdigit:]]{4}-[[:xdigit:]]{4}-[[:xdigit:]]{4}-[[:xdigit:]]{12}' "$1" | sed -n '1 { s/session id: //; p; q; }'
}
export -f session_from_log

# 检查文件是否包含非空白字符
inbox_has_content() {
  [ -s "$1" ] && grep -q '[^[:space:]]' "$1"
}
export -f inbox_has_content

# 检查 PID 是否为合法数字且进程存活
is_pid_alive() {
  local pid="${1:-}"
  [ -n "$pid" ] || return 1
  case "$pid" in
    *[!0-9]*) return 1 ;;
  esac
  kill -0 "$pid" 2>/dev/null
}
export -f is_pid_alive

# 检查后台 worker 进程是否存活
is_worker_alive() {
  local dir="$1"
  local wpid=""
  [ -s "$dir/worker-pid" ] || return 1
  wpid="$(cat "$dir/worker-pid" 2>/dev/null || true)"
  is_pid_alive "$wpid"
}
export -f is_worker_alive

now_ts() {
  if [ -n "${EPOCHSECONDS:-}" ]; then
    printf '%s' "$EPOCHSECONDS"
  else
    date +%s
  fi
}
export -f now_ts

# 获取清理锁。清理锁只在毫秒级持有；持有者被强杀遗留的清理锁超过 10 秒后视为过期并移除
take_cleanup_lock() {
  local clean="$1" mt=0
  mkdir "$clean" 2>/dev/null && return 0
  mt="$(stat -c %Y "$clean" 2>/dev/null || echo 0)"
  if [ "$mt" -gt 0 ] && [ $(( $(now_ts) - mt )) -gt 10 ]; then
    rmdir "$clean" 2>/dev/null || true
    mkdir "$clean" 2>/dev/null && return 0
  fi
  return 1
}
export -f take_cleanup_lock

# 通用的目录锁，锁内写入持锁 PID，残留锁按 PID 存活清理，超时返回非 0 不得放行
acquire_dir_lock() {
  local dir="$1" lock_name="$2" label="$3"
  local lock="$dir/$lock_name"
  local cleanup_lock="$dir/$lock_name.cleanup"
  local self_pid="${BASHPID:-$$}"
  local max_tries="${CODEX_RUN_LOCK_TRIES:-50}"
  local tries=0
  local missing_pid_tries=0
  local lock_pid=""

  while ! mkdir "$lock" 2>/dev/null; do
    if [ -f "$lock/pid" ]; then
      lock_pid="$(cat "$lock/pid" 2>/dev/null || true)"
      case "$lock_pid" in
        ""|*[!0-9]*)
          missing_pid_tries=$((missing_pid_tries + 1))
          ;;
        *)
          missing_pid_tries=0
          if ! kill -0 "$lock_pid" 2>/dev/null; then
            if take_cleanup_lock "$cleanup_lock"; then
              lock_pid="$(cat "$lock/pid" 2>/dev/null || true)"
              if [ ! -f "$lock/pid" ] || { [ -n "$lock_pid" ] && ! kill -0 "$lock_pid" 2>/dev/null; }; then
                rm -rf "$lock" 2>/dev/null || true
              fi
              rmdir "$cleanup_lock" 2>/dev/null || true
              continue
            fi
          fi
          ;;
      esac
    else
      missing_pid_tries=$((missing_pid_tries + 1))
    fi

    if [ "$missing_pid_tries" -ge 5 ]; then
      if take_cleanup_lock "$cleanup_lock"; then
        lock_pid="$(cat "$lock/pid" 2>/dev/null || true)"
        if [ ! -f "$lock/pid" ] || [ -z "$lock_pid" ] || ! kill -0 "$lock_pid" 2>/dev/null; then
          rm -rf "$lock" 2>/dev/null || true
        fi
        rmdir "$cleanup_lock" 2>/dev/null || true
        missing_pid_tries=0
        continue
      fi
    fi

    tries=$((tries + 1))
    if [ "$tries" -ge "$max_tries" ]; then
      echo "获取${label}超时：$dir" >&2
      return 1
    fi
    sleep 0.1
  done

  if ! printf '%s\n' "$self_pid" > "$lock/pid.tmp" 2>/dev/null || ! mv -f "$lock/pid.tmp" "$lock/pid" 2>/dev/null; then
    rm -rf "$lock" 2>/dev/null || true
    echo "写入${label} PID 失败：$dir" >&2
    return 1
  fi
  return 0
}
export -f acquire_dir_lock

release_dir_lock() {
  local dir="$1" lock_name="$2"
  local lock="$dir/$lock_name"
  local self_pid="${BASHPID:-$$}"
  local lock_pid=""
  [ -d "$lock" ] || return 0
  lock_pid="$(cat "$lock/pid" 2>/dev/null || true)"
  if [ "$lock_pid" = "$self_pid" ]; then
    rm -rf "$lock" 2>/dev/null || true
  fi
}
export -f release_dir_lock

# 收件箱锁与任务锁（同时持锁时固定顺序：先任务锁，后收件箱锁）
acquire_inbox_lock() { acquire_dir_lock "$1" ".inbox.lock" "收件箱锁"; }
export -f acquire_inbox_lock

release_inbox_lock() { release_dir_lock "$1" ".inbox.lock"; }
export -f release_inbox_lock

acquire_task_lock() { acquire_dir_lock "$1" ".task.lock" "任务锁"; }
release_task_lock() { release_dir_lock "$1" ".task.lock"; }

release_task_and_inbox_locks() {
  release_inbox_lock "$1"
  release_task_lock "$1"
}

# 向 inbox.md 追加内容（持锁状态下调用）
append_inbox() {
  local dir="$1" text="$2"
  if inbox_has_content "$dir/inbox.md"; then
    printf '\n%s\n' "$text" >> "$dir/inbox.md"
  else
    printf '%s\n' "$text" > "$dir/inbox.md"
  fi
}

# 结束进程及其子进程树（Windows/MSYS2 下借助 winpid + taskkill）
kill_pid_tree() {
  local pid="$1"
  [ -n "$pid" ] || return 0
  if [ -r "/proc/$pid/winpid" ]; then
    local winpid
    winpid="$(cat "/proc/$pid/winpid" 2>/dev/null || true)"
    if [ -n "$winpid" ] && command -v taskkill >/dev/null 2>&1; then
      taskkill //F //T //PID "$winpid" > /dev/null 2>&1 || true
    fi
  fi
  kill "$pid" 2>/dev/null || true
}

# 确认旧 worker 与子进程均已退出
ensure_old_worker_exited() {
  local dir="$1"
  local tries=0
  local wpid="" pid=""
  while [ "$tries" -lt 50 ]; do
    local alive=0
    local worker_alive=0
    if [ -f "$dir/worker-pid" ]; then
      wpid="$(cat "$dir/worker-pid" 2>/dev/null || true)"
      if is_pid_alive "$wpid"; then
        alive=1
        worker_alive=1
      fi
    fi
    if [ -f "$dir/pid" ]; then
      pid="$(cat "$dir/pid" 2>/dev/null || true)"
      if is_pid_alive "$pid"; then
        alive=1
        if [ -f "$dir/timeout" ] || [ "$worker_alive" = "0" ]; then
          kill_pid_tree "$pid"
        fi
      fi
    fi
    [ "$alive" = "0" ] && return 0
    sleep 0.1
    tries=$((tries + 1))
  done
  return 1
}

# 合并 inbox.processing 与 inbox.md 内容输出到 stdout，供临时文件写入使用
merge_inbox_for_restore() {
  local dir="$1"
  if inbox_has_content "$dir/inbox.md"; then
    cat "$dir/inbox.processing" && printf '\n' && cat "$dir/inbox.md"
  else
    cat "$dir/inbox.processing"
  fi
}
export -f merge_inbox_for_restore

# 若当前 amend 轮次未成功完成，先把 inbox.processing 与 inbox.md 合并写入临时文件，
# 再替换 inbox.md；两步均成功后才删除 inbox.processing，任一步失败则保留源文件并返回非 0。
restore_processing_inbox() {
  local dir="$1"
  [ -f "$dir/inbox.processing" ] || return 0
  local tmp="${CODEX_RUN_RESTORE_TMP:-$dir/inbox.restore.tmp}"

  if [ "${CODEX_RUN_FAIL_RESTORE_WRITE:-0}" = "1" ]; then
    printf '\n=== error: failed to write restore temp file for inbox.processing ===\n' >> "$dir/log.txt" 2>/dev/null || true
    return 1
  fi

  if ! merge_inbox_for_restore "$dir" 2>/dev/null > "$tmp"; then
    rm -f "$tmp" 2>/dev/null || true
    printf '\n=== error: failed to write restore temp file for inbox.processing ===\n' >> "$dir/log.txt" 2>/dev/null || true
    return 1
  fi

  if [ "${CODEX_RUN_FAIL_RESTORE_REPLACE:-0}" = "1" ] || ! mv -f "$tmp" "$dir/inbox.md" 2>/dev/null; then
    rm -f "$tmp" 2>/dev/null || true
    printf '\n=== error: failed to replace inbox.md from restore temp file ===\n' >> "$dir/log.txt" 2>/dev/null || true
    return 1
  fi

  rm -f "$dir/inbox.processing"
}
export -f restore_processing_inbox

# 已持有任务锁时，处理 worker 异常退出（无 status 且无 timeout，worker 已死亡）
recover_dead_worker_locked() {
  local dir="$1"
  [ -f "$dir/started" ] || return 0
  if [ -f "$dir/status" ] || [ -f "$dir/timeout" ]; then
    return 0
  fi
  if is_worker_alive "$dir"; then
    return 0
  fi

  if [ -f "$dir/pid" ]; then
    local cpid
    cpid="$(cat "$dir/pid" 2>/dev/null || true)"
    if is_pid_alive "$cpid"; then
      kill_pid_tree "$cpid"
      local tries=0
      while [ "$tries" -lt 20 ] && is_pid_alive "$cpid"; do
        sleep 0.1
        tries=$((tries + 1))
      done
    fi
    rm -f "$dir/pid"
  fi
  rm -f "$dir/worker-pid" "$dir/worker-pid.tmp" "$dir/worker-pid.launch.tmp" "$dir/worker-pid.worker.tmp"

  acquire_inbox_lock "$dir" || return 1
  if ! restore_processing_inbox "$dir"; then
    release_inbox_lock "$dir"
    return 1
  fi
  printf '\n=== error: worker 异常退出（进程已结束且未写入状态） ===\n' >> "$dir/log.txt"
  echo "1" > "$dir/status"
  release_inbox_lock "$dir"
  return 0
}

# 检查并在必要时恢复异常退出的 worker
recover_dead_worker_if_needed() {
  local dir="$1"
  [ -f "$dir/started" ] || return 0
  if [ -f "$dir/status" ] || [ -f "$dir/timeout" ]; then
    return 0
  fi
  if is_worker_alive "$dir"; then
    return 0
  fi

  acquire_task_lock "$dir" || return 1
  trap 'release_task_and_inbox_locks "$dir"' EXIT INT TERM HUP
  local rc=0
  recover_dead_worker_locked "$dir" || rc=$?
  release_task_and_inbox_locks "$dir"
  trap - EXIT INT TERM HUP
  return "$rc"
}

# 置 timeout 后清理进程树，并等待旧 worker 退出及写完 status 再返回
handle_timeout_cleanup() {
  local dir="$1"
  local pid="" wpid=""
  local tries=0

  touch "$dir/timeout"
  if [ -f "$dir/pid" ]; then
    pid="$(cat "$dir/pid" 2>/dev/null || true)"
    kill_pid_tree "$pid"
  fi

  while [ "$tries" -lt 100 ]; do
    local worker_alive=0
    if [ -f "$dir/worker-pid" ]; then
      wpid="$(cat "$dir/worker-pid" 2>/dev/null || true)"
      if is_pid_alive "$wpid"; then
        worker_alive=1
      fi
    fi
    if [ "$worker_alive" = "1" ] && [ -f "$dir/pid" ]; then
      pid="$(cat "$dir/pid" 2>/dev/null || true)"
      if is_pid_alive "$pid"; then
        kill_pid_tree "$pid"
      fi
    fi
    if [ "$worker_alive" = "0" ] && [ -f "$dir/status" ]; then
      break
    fi
    sleep 0.1
    tries=$((tries + 1))
  done

  if [ -f "$dir/worker-pid" ]; then
    wpid="$(cat "$dir/worker-pid" 2>/dev/null || true)"
    if is_pid_alive "$wpid"; then
      kill_pid_tree "$wpid"
    fi
  fi
  if [ ! -f "$dir/status" ]; then
    if acquire_task_lock "$dir"; then
      trap 'release_task_and_inbox_locks "$dir"' EXIT INT TERM HUP
      if [ ! -f "$dir/status" ]; then
        if acquire_inbox_lock "$dir"; then
          restore_processing_inbox "$dir" || true
          [ -f "$dir/status" ] || echo "143" > "$dir/status"
          release_inbox_lock "$dir"
        fi
      fi
      release_task_lock "$dir"
      trap - EXIT INT TERM HUP
    fi
  fi
}

# 构造 codex exec resume 公共参数（存入全局数组 RESUME_ARGS），无沙箱，见头部说明
build_resume_args() {
  local model="$1" effort="$2"
  RESUME_ARGS=(-m "$model" -c "model_reasoning_effort=$effort" --dangerously-bypass-approvals-and-sandbox)
}
export -f build_resume_args

# worker 退出（EXIT）时释放收件箱锁并移除自身 worker-pid。
# 读取全局变量 WORKER_DIR/WORKER_PID：trap 在函数返回后执行，函数内 local 已失效。
# 不对 INT/TERM/HUP 设置清理：信号结束时由锁存活检测与 worker 死亡恢复接管。
worker_exit_cleanup() {
  release_inbox_lock "$WORKER_DIR"
  if [ "$(cat "$WORKER_DIR/worker-pid" 2>/dev/null || true)" = "$WORKER_PID" ]; then
    rm -f "$WORKER_DIR/worker-pid"
  fi
  return 0
}
export -f worker_exit_cleanup

# 后台运行主循环：首轮（start/resume）结束后检查 inbox.md，非空则同会话 amend 续跑直到清空
run_codex_worker() {
  local mode="$1" root="$2" model="$3" effort="$4" sandbox="$5" dir="$6"
  local raw_add_dir="$7" session="$8" extra_prompt="${9:-}"
  local code=0
  local self_pid="${BASHPID:-$$}"

  WORKER_DIR="$dir"
  WORKER_PID="$self_pid"
  printf '%s\n' "$self_pid" > "$dir/worker-pid.worker.tmp" && mv -f "$dir/worker-pid.worker.tmp" "$dir/worker-pid"
  trap worker_exit_cleanup EXIT

  case "$mode" in
    start)
      # 无沙箱、无审批运行（见头部说明），不传 -s 与 --full-auto
      codex exec -C "$root" --add-dir "$raw_add_dir" -m "$model" -c "model_reasoning_effort=$effort" --dangerously-bypass-approvals-and-sandbox -o "$dir/result.md" - < "$dir/prompt.md" > "$dir/log.txt" 2>&1 &
      echo $! > "$dir/pid"
      wait $!
      code=$?
      rm -f "$dir/pid"
      session="$(session_from_log "$dir/log.txt")"
      [ -z "$session" ] || printf '%s\n' "$session" > "$dir/session"
      ;;
    resume)
      cd "$root" || { code=2; }
      if [ "$code" = "0" ]; then
        build_resume_args "$model" "$effort"
        {
          printf '额度已恢复，继续完成原任务，完成后按原要求输出最终回复。\n'
          [ -z "$extra_prompt" ] || printf '%s\n' "$extra_prompt"
        } | codex exec resume "${RESUME_ARGS[@]}" -o "$dir/result.md" "$session" - >> "$dir/log.txt" 2>&1 &
        echo $! > "$dir/pid"
        wait $!
        code=$?
        rm -f "$dir/pid"
      fi
      ;;
    inbox)
      code=0
      ;;
  esac

  while true; do
    if [ "$code" != "0" ] || [ -f "$dir/timeout" ]; then
      if ! acquire_inbox_lock "$dir"; then
        printf '\n=== error: failed to acquire inbox lock on failure path ===\n' >> "$dir/log.txt"
        return 1
      fi
      if ! restore_processing_inbox "$dir"; then
        if [ "$code" != "0" ]; then
          echo "$code" > "$dir/status"
        else
          echo "143" > "$dir/status"
        fi
        release_inbox_lock "$dir"
        return 1
      fi
      echo "$code" > "$dir/status"
      release_inbox_lock "$dir"
      break
    fi

    if ! acquire_inbox_lock "$dir"; then
      printf '\n=== error: failed to acquire inbox lock ===\n' >> "$dir/log.txt"
      return 1
    fi
    if ! inbox_has_content "$dir/inbox.md"; then
      [ -f "$dir/inbox.md" ] && : > "$dir/inbox.md"
      echo "0" > "$dir/status"
      release_inbox_lock "$dir"
      break
    fi

    if [ -z "$session" ] && [ -f "$dir/session" ]; then
      session="$(cat "$dir/session")"
    fi
    if [ -z "$session" ] && [ -f "$dir/log.txt" ]; then
      session="$(session_from_log "$dir/log.txt")"
      [ -z "$session" ] || printf '%s\n' "$session" > "$dir/session"
    fi
    if [ -z "$session" ]; then
      printf '\n=== amend failed: missing session id ===\n' >> "$dir/log.txt"
      echo "2" > "$dir/status"
      release_inbox_lock "$dir"
      break
    fi

    mv "$dir/inbox.md" "$dir/inbox.processing"
    : > "$dir/inbox.md"
    release_inbox_lock "$dir"

    printf '\n=== resume (amend) %s ===\n' "$(date '+%Y-%m-%d %H:%M:%S')" >> "$dir/log.txt"
    wc -l < "$dir/log.txt" > "$dir/log-start"

    if ! cd "$root"; then
      code=2
      continue
    fi
    build_resume_args "$model" "$effort"
    {
      printf '以下是同一任务的口径修正，在已完成工作基础上按修正调整，不要重做已完成且不受影响的部分：\n'
      cat "$dir/inbox.processing"
      printf '\n'
    } | codex exec resume "${RESUME_ARGS[@]}" -o "$dir/result.md" "$session" - >> "$dir/log.txt" 2>&1 &
    echo $! > "$dir/pid"
    wait $!
    code=$?
    rm -f "$dir/pid"

    if [ "$code" = "0" ] && [ ! -f "$dir/timeout" ]; then
      rm -f "$dir/inbox.processing"
    fi
  done
}
export -f run_codex_worker

launch_worker() {
  local mode="$1" extra_prompt="${2:-}"
  local raw_add_dir="$add_dir"
  nohup bash -c 'run_codex_worker "$@"' codex-run "$mode" "$root" "$model" "$effort" "$sandbox" "$dir" "$raw_add_dir" "$session" "$extra_prompt" > /dev/null 2>&1 &
  local wpid=$!
  if kill -0 "$wpid" 2>/dev/null && [ ! -f "$dir/status" ]; then
    printf '%s\n' "$wpid" > "$dir/worker-pid.launch.tmp" && mv -f "$dir/worker-pid.launch.tmp" "$dir/worker-pid"
  fi
}

cmd="${1:-}"
[ -n "$cmd" ] || usage

if [ "$cmd" = "quota" ]; then
  rl="$(find_rate_limits)"
  if [ -z "$rl" ]; then
    echo "UNKNOWN"
    exit 1
  fi
  read -r p_used p_reset s_used s_reset <<< "$rl"
  echo "5h_used=$(ceil_pct "$p_used")% 5h_reset=$(fmt_time "$p_reset") weekly_used=$(ceil_pct "$s_used")% weekly_reset=$(fmt_time "$s_reset")"
  exit 0
fi

root="$(git rev-parse --show-toplevel 2>/dev/null)" || { echo "当前目录不在 git 仓库中" >&2; exit 2; }
runs="$root/.claude/codex-runs"

raw_id="${2:-}"
[ -n "$raw_id" ] || usage
if [ "$cmd" = "amend" ] || [ "$cmd" = "--amend" ]; then
  id="$(resolve_id "$raw_id")"
else
  check_id "$raw_id"
  id="$raw_id"
fi
dir="$runs/$id"

case "$cmd" in
  start)
    sandbox="${3:-}"
    model="${4:-}"
    effort="${5:-}"
    case "$sandbox" in
      workspace-write|read-only) ;;
      *) usage ;;
    esac
    [ -n "$model" ] && [ -n "$effort" ] || usage
    command -v codex >/dev/null 2>&1 || { echo "未找到 codex 命令，请先安装：npm i -g @openai/codex" >&2; exit 3; }
    [ -f "$dir/prompt.md" ] || { echo "指令文件不存在：$dir/prompt.md" >&2; exit 2; }

    acquire_task_lock "$dir" || exit 1
    trap 'release_task_and_inbox_locks "$dir"' EXIT INT TERM HUP

    if [ -f "$dir/started" ] && [ ! -f "$dir/status" ]; then
      if [ ! -f "$dir/timeout" ] && is_worker_alive "$dir"; then
        release_task_and_inbox_locks "$dir"
        trap - EXIT INT TERM HUP
        echo "任务仍在运行：$id" >&2
        exit 2
      fi
      if ! ensure_old_worker_exited "$dir"; then
        release_task_and_inbox_locks "$dir"
        trap - EXIT INT TERM HUP
        echo "旧进程仍在运行或退出中：$id" >&2
        exit 2
      fi
    fi

    acquire_inbox_lock "$dir" || exit 1
    [ -f "$runs/.gitignore" ] || printf '*\n' > "$runs/.gitignore"
    rm -f "$dir/result.md" "$dir/log.txt" "$dir/status" "$dir/pid" "$dir/worker-pid" "$dir/worker-pid.tmp" "$dir/worker-pid.launch.tmp" "$dir/worker-pid.worker.tmp" "$dir/started" "$dir/started.tmp" "$dir/timeout" "$dir/session" "$dir/log-start" "$dir/add-dir" "$dir/inbox.md" "$dir/inbox.processing" "$dir/inbox.restore.tmp"
    : > "$dir/inbox.md"
    add_dir="$(dirname "$root")"
    printf '%s\n' "$model" > "$dir/model"
    printf '%s\n' "$effort" > "$dir/effort"
    printf '%s\n' "$sandbox" > "$dir/sandbox"
    printf '%s\n' "$add_dir" > "$dir/add-dir"
    date +%s > "$dir/started.tmp" && mv -f "$dir/started.tmp" "$dir/started"
    session=""
    launch_worker "start" ""  # 工作区根目录（三个仓库的上级）一并可写
    release_task_and_inbox_locks "$dir"
    trap - EXIT INT TERM HUP
    echo "STARTED $id"
    ;;
  resume)
    [ "$#" -le 3 ] || usage
    command -v codex >/dev/null 2>&1 || { echo "未找到 codex 命令，请先安装：npm i -g @openai/codex" >&2; exit 3; }
    [ -d "$dir" ] || { echo "找不到会话 ID：$id" >&2; exit 2; }

    acquire_task_lock "$dir" || exit 1
    trap 'release_task_and_inbox_locks "$dir"' EXIT INT TERM HUP

    if [ -f "$dir/started" ] && [ ! -f "$dir/status" ] && [ ! -f "$dir/timeout" ]; then
      if is_worker_alive "$dir"; then
        release_task_and_inbox_locks "$dir"
        trap - EXIT INT TERM HUP
        echo "任务仍在运行：$id" >&2
        exit 2
      fi
      if ! recover_dead_worker_locked "$dir"; then
        release_task_and_inbox_locks "$dir"
        trap - EXIT INT TERM HUP
        echo "恢复异常退出 worker 状态失败：$id" >&2
        exit 1
      fi
    fi

    if ! ensure_old_worker_exited "$dir"; then
      release_task_and_inbox_locks "$dir"
      trap - EXIT INT TERM HUP
      echo "旧进程仍在运行或退出中：$id" >&2
      exit 2
    fi

    session=""
    [ ! -f "$dir/session" ] || session="$(cat "$dir/session")"
    if [ -z "$session" ] && [ -f "$dir/log.txt" ]; then
      session="$(session_from_log "$dir/log.txt")"
    fi
    if [ -z "$session" ]; then
      release_task_and_inbox_locks "$dir"
      trap - EXIT INT TERM HUP
      echo "找不到会话 ID：$id" >&2
      exit 2
    fi
    if [ ! -s "$dir/model" ] || [ ! -s "$dir/effort" ] || [ ! -s "$dir/sandbox" ]; then
      release_task_and_inbox_locks "$dir"
      trap - EXIT INT TERM HUP
      echo "缺少运行参数：$id" >&2
      exit 2
    fi
    model="$(cat "$dir/model")"
    effort="$(cat "$dir/effort")"
    sandbox="$(cat "$dir/sandbox")"
    if [ "$sandbox" != "read-only" ] && [ ! -s "$dir/add-dir" ]; then
      release_task_and_inbox_locks "$dir"
      trap - EXIT INT TERM HUP
      echo "缺少运行参数：$id" >&2
      exit 2
    fi
    add_dir=""
    [ ! -f "$dir/add-dir" ] || add_dir="$(cat "$dir/add-dir")"

    acquire_inbox_lock "$dir" || exit 1
    if ! restore_processing_inbox "$dir"; then
      release_task_and_inbox_locks "$dir"
      trap - EXIT INT TERM HUP
      echo "回写 inbox.processing 失败：$id" >&2
      exit 1
    fi
    printf '%s\n' "$session" > "$dir/session"
    printf '\n=== resume %s ===\n' "$(date '+%Y-%m-%d %H:%M:%S')" >> "$dir/log.txt"
    wc -l < "$dir/log.txt" > "$dir/log-start"
    date +%s > "$dir/started.tmp" && mv -f "$dir/started.tmp" "$dir/started"
    rm -f "$dir/status" "$dir/timeout" "$dir/pid" "$dir/worker-pid" "$dir/worker-pid.tmp" "$dir/worker-pid.launch.tmp" "$dir/worker-pid.worker.tmp"
    launch_worker "resume" "${3:-}"
    release_task_and_inbox_locks "$dir"
    trap - EXIT INT TERM HUP
    echo "STARTED $id"
    ;;
  amend|--amend)
    [ -f "$dir/started" ] || { echo "任务未启动：$id" >&2; exit 2; }
    amend_text=""
    if [ "$#" -eq 3 ]; then
      case "$3" in
        -f)
          usage
          ;;
        -)
          amend_text="$(cat)"
          ;;
        *)
          amend_text="$3"
          ;;
      esac
    elif [ "$#" -eq 4 ] && [ "$3" = "-f" ]; then
      [ -f "$4" ] || { echo "修正文件不存在：$4" >&2; exit 2; }
      amend_text="$(cat "$4")"
    else
      usage
    fi
    if ! printf '%s' "$amend_text" | grep -q '[^[:space:]]'; then
      echo "修正内容不能为空：$id" >&2
      exit 2
    fi

    acquire_inbox_lock "$dir" || exit 1
    trap 'release_inbox_lock "$dir"' EXIT INT TERM HUP

    if [ ! -f "$dir/status" ] && [ ! -f "$dir/timeout" ] && is_worker_alive "$dir"; then
      append_inbox "$dir" "$amend_text"
      release_inbox_lock "$dir"
      trap - EXIT INT TERM HUP
      echo "QUEUED $id"
      exit 0
    fi

    if [ -f "$dir/status" ]; then
      prev_status="$(cat "$dir/status")"
      if [ "$prev_status" != "0" ] || [ -f "$dir/timeout" ]; then
        append_inbox "$dir" "$amend_text"
        release_inbox_lock "$dir"
        trap - EXIT INT TERM HUP
        echo "QUEUED $id (status=$prev_status)"
        exit 0
      fi
    fi

    # 检查异常退出 worker 或 status=0 自动续跑时，固定按先任务锁、后收件箱锁顺序加锁
    release_inbox_lock "$dir"
    trap - EXIT INT TERM HUP

    acquire_task_lock "$dir" || exit 1
    trap 'release_task_and_inbox_locks "$dir"' EXIT INT TERM HUP

    if [ ! -f "$dir/status" ] && [ ! -f "$dir/timeout" ] && ! is_worker_alive "$dir"; then
      if ! recover_dead_worker_locked "$dir"; then
        release_task_and_inbox_locks "$dir"
        trap - EXIT INT TERM HUP
        echo "恢复异常退出 worker 状态失败：$id" >&2
        exit 1
      fi
    fi

    acquire_inbox_lock "$dir" || exit 1

    if [ ! -f "$dir/status" ]; then
      append_inbox "$dir" "$amend_text"
      release_task_and_inbox_locks "$dir"
      trap - EXIT INT TERM HUP
      if [ -f "$dir/timeout" ]; then
        echo "QUEUED $id (status=143)"
      else
        echo "QUEUED $id"
      fi
      exit 0
    fi

    prev_status="$(cat "$dir/status")"
    if [ "$prev_status" != "0" ] || [ -f "$dir/timeout" ]; then
      append_inbox "$dir" "$amend_text"
      release_task_and_inbox_locks "$dir"
      trap - EXIT INT TERM HUP
      echo "QUEUED $id (status=$prev_status)"
      exit 0
    fi

    session=""
    [ ! -f "$dir/session" ] || session="$(cat "$dir/session")"
    if [ -z "$session" ] && [ -f "$dir/log.txt" ]; then
      session="$(session_from_log "$dir/log.txt")"
    fi
    if [ -z "$session" ] || [ ! -s "$dir/model" ] || [ ! -s "$dir/effort" ] || [ ! -s "$dir/sandbox" ]; then
      release_task_and_inbox_locks "$dir"
      trap - EXIT INT TERM HUP
      echo "缺少会话 ID 或运行参数，无法自动续跑：$id" >&2
      exit 2
    fi
    model="$(cat "$dir/model")"
    effort="$(cat "$dir/effort")"
    sandbox="$(cat "$dir/sandbox")"
    add_dir=""
    [ ! -f "$dir/add-dir" ] || add_dir="$(cat "$dir/add-dir")"
    if [ "$sandbox" != "read-only" ] && [ -z "$add_dir" ]; then
      release_task_and_inbox_locks "$dir"
      trap - EXIT INT TERM HUP
      echo "缺少 add-dir 参数，无法自动续跑：$id" >&2
      exit 2
    fi
    if ! command -v codex >/dev/null 2>&1; then
      release_task_and_inbox_locks "$dir"
      trap - EXIT INT TERM HUP
      echo "未找到 codex 命令，请先安装：npm i -g @openai/codex" >&2
      exit 3
    fi
    if ! ensure_old_worker_exited "$dir"; then
      release_task_and_inbox_locks "$dir"
      trap - EXIT INT TERM HUP
      echo "旧进程仍在退出中，无法自动续跑：$id" >&2
      exit 2
    fi

    append_inbox "$dir" "$amend_text"
    printf '%s\n' "$session" > "$dir/session"
    date +%s > "$dir/started.tmp" && mv -f "$dir/started.tmp" "$dir/started"
    rm -f "$dir/status" "$dir/pid" "$dir/worker-pid" "$dir/worker-pid.tmp" "$dir/worker-pid.launch.tmp" "$dir/worker-pid.worker.tmp"
    launch_worker "inbox" ""
    release_task_and_inbox_locks "$dir"
    trap - EXIT INT TERM HUP
    echo "RESUMED $id"
    ;;
  wait)
    [ -f "$dir/started" ] || { echo "任务未启动：$id" >&2; exit 2; }
    waited=0
    while [ ! -f "$dir/status" ] && [ "$waited" -lt "$WAIT_SECONDS" ]; do
      if [ -f "$dir/timeout" ]; then
        handle_timeout_cleanup "$dir"
        break
      fi
      started_ts="$(cat "$dir/started" 2>/dev/null || true)"
      if [ -n "$started_ts" ] && [ $(( $(date +%s) - started_ts )) -ge "$MAX_SECONDS" ]; then
        handle_timeout_cleanup "$dir"
        break
      fi
      if ! recover_dead_worker_if_needed "$dir"; then
        echo "恢复异常退出 worker 状态失败：$id" >&2
        exit 1
      fi
      if [ -f "$dir/status" ] || [ -f "$dir/timeout" ]; then
        break
      fi
      step="$POLL_INTERVAL"
      rem=$((WAIT_SECONDS - waited))
      [ "$rem" -lt "$step" ] && step="$rem"
      sleep "$step"
      waited=$((waited + step))
    done
    if [ ! -f "$dir/status" ] && [ ! -f "$dir/timeout" ]; then
      if ! recover_dead_worker_if_needed "$dir"; then
        echo "恢复异常退出 worker 状态失败：$id" >&2
        exit 1
      fi
    fi
    if [ -f "$dir/timeout" ]; then
      if [ ! -f "$dir/status" ]; then
        handle_timeout_cleanup "$dir"
      fi
      echo "TIMEOUT"
    elif [ -f "$dir/status" ]; then
      # 等待 worker 完成锁释放与退出清理，避免 wait 返回后调用方立即操作运行目录时撞上尾声清理
      finish_tries=0
      while [ "$finish_tries" -lt 20 ] && is_worker_alive "$dir"; do
        sleep 0.05
        finish_tries=$((finish_tries + 1))
      done
      code="$(cat "$dir/status")"
      if [ "$code" = "0" ]; then
        echo "DONE 0"
        exit 0
      fi
      exhausted=0
      p_used=0; p_reset=0; s_used=0; s_reset=0; have_rl=0
      rl="$(find_rate_limits)"
      if [ -n "$rl" ]; then
        have_rl=1
        read -r p_used p_reset s_used s_reset <<< "$rl"
      fi
      log_start=1
      [ ! -f "$dir/log-start" ] || log_start="$(cat "$dir/log-start")"
      if [ -f "$dir/log.txt" ] && sed -n "${log_start},\$p" "$dir/log.txt" | tail -n 50 | grep -Eiq "$QUOTA_PATTERN"; then
        exhausted=1
      fi
      now="$(date +%s)"
      if [ "$have_rl" = "1" ]; then
        # 已过重置时间的窗口视为已恢复，不参与耗尽判定
        if [ "$p_reset" -gt "$now" ] && ge "$p_used" 100; then exhausted=1; fi
        if [ "$s_reset" -gt "$now" ] && ge "$s_used" 100; then exhausted=1; fi
      fi
      if [ "$exhausted" = "0" ]; then
        echo "DONE $code"
      elif [ "$have_rl" = "0" ]; then
        echo "QUOTA 5h UNKNOWN UNKNOWN"
      else
        s_left=$((100 - $(ceil_pct "$s_used")))
        # 周窗口已过重置时间则视为已恢复
        [ "$s_reset" -le "$now" ] && s_left=100
        if [ "$s_left" -lt 10 ]; then
          echo "QUOTA weekly ${s_left}% $(fmt_time "$s_reset")"
        else
          echo "QUOTA 5h $(fmt_time "$p_reset") ${s_left}%"
        fi
      fi
    else
      echo "RUNNING"
    fi
    ;;
  *)
    usage
    ;;
esac
