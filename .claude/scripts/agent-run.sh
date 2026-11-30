#!/usr/bin/env bash
# 调用 Qoder CN、CodeBuddy、Command Code、pi 或 agy 以非交互模式执行任务。接口与 codex-run.sh 对齐，
# 工具、模型与 reasoning effort 由调用方传入，脚本内不设默认值。
#
# 用法（在目标仓库目录内运行，该仓库即工具的工作目录）：
#   bash <本脚本路径> start <qoder|codebuddy|commandcode|pi|agy> <任务ID> <workspace-write|read-only> <模型> <effort>
#   bash <本脚本路径> wait  <任务ID>
#
# 每个任务的文件都在 <仓库根>/.claude/agent-runs/<任务ID>/ 下：
#   prompt.md       发给工具的指令（调用 start 前写好），经 stdin 传入
#   result.md       工具的最终回复（stdout）
#   log.txt         stderr 与脚本写入的说明
#   tool            本次使用的工具
#   perm            本次使用的权限模式
#   model           本次使用的模型
#   effort          本次使用的 reasoning effort
#   status          退出码（运行结束后生成）
#   pid             运行中的外部工具进程号
#   winpid          外部工具的 Windows 进程号（存在时记录）
#   worker-pid      后台包装进程号
#   worker-winpid   后台包装进程的 Windows 进程号（存在时记录）
#   started         启动时间（Unix 秒）
#   timeout         超时标记（超时后生成）
#   cleanup-failed  超时清理未能确认进程退出的锁定标记（清理确认后移除）
#   fp-before / fp-after  read-only 模式下运行前后的工作区文件快照（SHA-256 内容摘要与大小）
#   modified-files  read-only 模式下检测到变化的文件列表（A/D/M）
#
# start 的五个参数都必填，缺任一个输出用法并以退出码 2 结束。
#
# wait 每次最多等待 100 秒（AGENT_RUN_WAIT_SECONDS 可覆盖），输出以下之一：
#   RUNNING              仍在运行，继续调用 wait
#   DONE <退出码>         运行结束，0 表示成功；3 表示退出码 0 但无输出；4 表示 read-only 快照或比较出错；5 表示 Command Code 配置还原失败（超时清理中还原失败也为 5）；137 表示后台进程异常退出
#   TIMEOUT              运行超过 60 分钟（AGENT_RUN_MAX_SECONDS 可覆盖），已确认进程树退出
#   CLEANUP_FAILED       超时后未能确认 worker 或子进程树退出，任务 ID 保持锁定直至确认无残留进程
#   QUOTA <工具>          非 0 退出（或无有效输出），且 log.txt 最后 50 行或 result.md 最后 20 行匹配 QUOTA_PATTERN
#   MODIFIED <退出码>     read-only 运行期间工作区发生变化（详见 modified-files 与 log.txt）
#
# 各工具的调用方式（均以仓库根为工作目录）：
#   qoder        qoderclicn -p -m <模型> --reasoning-effort <effort> -w <仓库根> --no-session-persistence
#                --permission-mode bypass_permissions
#                read-only 另加 --disallowed-tools Edit --disallowed-tools Write --disallowed-tools NotebookEdit
#                （qodercn.cmd 是转给 PowerShell 的包装，直接调用 qoderclicn.exe）
#   codebuddy    codebuddy -p --model <模型> --effort <effort> --permission-mode bypassPermissions --no-session-persistence
#                read-only 另加 --tools Read,Glob,Grep,Bash,PowerShell
#                （bypassPermissions 下 --disallowedTools 不生效，改用工具白名单）
#   commandcode  commandcode -p -m <模型> --effort <effort> -t --skip-onboarding --no-auto-update --yolo --no-session
#                plan 模式会拦截 shell，--config 也不支持 permissions.deny，read-only 只靠提示词约束与运行后指纹检查。
#                --effort 会写回 ~/.commandcode/config.json，运行结束后按锁保护与引用计数还原该模型原有的值。
#   pi           pi -p --model <provider/模型> --thinking <effort> --no-session
#                read-only 另加 --exclude-tools edit,write
#   agy          agy --model <模型> --effort <effort> --output-format text --mode <plan|accept-edits> --dangerously-skip-permissions
#                prompt 经 stdin 传入，不加 -p：-p 会把后续参数当作提示词，-p=- 会把字面 "-" 当作提示词。
#                read-only 用 --mode plan，workspace-write 用 --mode accept-edits；
#                当前账号不可用 --mode auto（报 not available for this account 并回退默认模式）。
#                两种模式都加 --dangerously-skip-permissions：无头模式下 shell 权限只能靠它放行。
#                read-only 的只读约束靠 plan 模式，并由运行前后的指纹检查兜底。
# 所有工具退出码为 0 但 result.md 为空（或只含空白）时，在 log.txt 追加“<工具> 无输出，视为运行失败”，以退出码 3 结束。
# read-only 下各工具仍可通过 shell 写文件，脚本以运行前后的工作区快照检查兜底并记录 modified-files。

set -u

# 额度类报错的匹配模式（grep -Ei 扩展正则，大小写不敏感），需要补充时在此追加。
# 只在非 0 退出或空输出时检查，避免把审查结论中正常出现的“额度”误判为额度耗尽。
QUOTA_PATTERN='quota|rate.?limit|usage.?limit|\b429\b|too many requests|insufficient[ _-]?(balance|credits?|quota)|out of credits|resource.?exhausted|额度(已)?(用尽|耗尽|不足)|余额不足|限流|次数(已)?用尽|用量(已)?(用尽|耗尽|超出)|配额(已)?(用尽|耗尽|不足)|请求过于频繁|已达(用量|调用)?上限'

MAX_SECONDS="${AGENT_RUN_MAX_SECONDS:-3600}"
WAIT_SECONDS="${AGENT_RUN_WAIT_SECONDS:-100}"
POLL_INTERVAL="${AGENT_RUN_POLL_INTERVAL:-5}"
LOCK_TRIES="${AGENT_RUN_LOCK_TRIES:-100}"
CLEANUP_TRIES="${AGENT_RUN_CLEANUP_TRIES:-50}"

usage() {
  echo "用法：$0 start <qoder|codebuddy|commandcode|pi|agy> <任务ID> <workspace-write|read-only> <模型> <effort> | wait <任务ID>" >&2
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

strip_cr() {
  printf '%s' "${1%$'\r'}"
}

now_ts() {
  if [ -n "${EPOCHSECONDS:-}" ]; then
    printf '%s' "$EPOCHSECONDS"
  else
    date +%s
  fi
}

read_trimmed() {
  local f="$1" line="" out=""
  [ -f "$f" ] || return 1
  {
    while IFS= read -r line || [ -n "$line" ]; do
      out+="${line//$'\r'/}"
    done < "$f"
  } 2>/dev/null || return 1
  printf '%s' "$out"
}

to_native_path() {
  local p="$1"
  if command -v cygpath >/dev/null 2>&1; then
    cygpath -m "$p"
  else
    printf '%s' "$p"
  fi
}

to_posix_path() {
  local p="$1"
  if command -v cygpath >/dev/null 2>&1; then
    cygpath -u "$p"
  else
    printf '%s' "$p"
  fi
}

resolve_home() {
  if [ -n "${HOME:-}" ]; then
    printf '%s' "$HOME"
  elif [ -n "${USERPROFILE:-}" ]; then
    to_posix_path "$USERPROFILE"
  fi
}

# 生成工作区快照（只对 git ls-files 受检且未被忽略的文件计算 SHA-256 内容摘要与大小），
# 支持 Windows 与中文/空格路径；该检查仅作兜底，不能替代操作系统层面的只读权限。
snapshot_write() {
  local root_native out_native
  root_native="$(to_native_path "$1")"
  out_native="$(to_native_path "$2")"
  node -e '
    const { execFileSync } = require("child_process");
    const crypto = require("crypto");
    const fs = require("fs");
    const path = require("path");
    const [root, out] = process.argv.slice(1);
    const buf = execFileSync("git", ["-C", root, "ls-files", "-z", "-co", "--exclude-standard"], {
      maxBuffer: 64 * 1024 * 1024,
    });
    const files = buf.toString("utf8").split("\0").filter(Boolean);
    const chunk = Buffer.allocUnsafe(65536);
    function hashFile(p) {
      const h = crypto.createHash("sha256");
      const fd = fs.openSync(p, "r");
      try {
        let n;
        while ((n = fs.readSync(fd, chunk, 0, chunk.length, null)) > 0) {
          h.update(chunk.subarray(0, n));
        }
      } finally {
        fs.closeSync(fd);
      }
      return h.digest("hex");
    }
    const rows = [];
    for (const f of files) {
      const full = path.join(root, f);
      let st;
      try {
        st = fs.lstatSync(full);
      } catch (e) {
        if (e && e.code === "ENOENT") {
          rows.push(JSON.stringify(f) + "\tMISSING\t0");
          continue;
        }
        throw e;
      }
      if (st.isSymbolicLink()) {
        const target = fs.readlinkSync(full);
        const digest = crypto.createHash("sha256").update("SYMLINK:" + target).digest("hex");
        rows.push(JSON.stringify(f) + "\t" + digest + "\t" + st.size);
      } else if (st.isDirectory()) {
        rows.push(JSON.stringify(f) + "\tDIR\t0");
      } else {
        try {
          rows.push(JSON.stringify(f) + "\t" + hashFile(full) + "\t" + st.size);
        } catch (e) {
          if (e && e.code === "ENOENT") {
            rows.push(JSON.stringify(f) + "\tMISSING\t0");
            continue;
          }
          throw e;
        }
      }
    }
    rows.sort();
    const tmp = out + ".tmp." + process.pid;
    try {
      fs.writeFileSync(tmp, rows.join("\n") + (rows.length ? "\n" : ""), "utf8");
      fs.renameSync(tmp, out);
    } catch (e) {
      try { fs.unlinkSync(tmp); } catch (_) {}
      throw e;
    }
  ' "$root_native" "$out_native"
}

# 对比前后快照；无变化返回 0，有变化写入 diff_out（A/D/M）并返回 10，比较出错返回 2
snapshot_diff() {
  local before_native after_native diff_native
  before_native="$(to_native_path "$1")"
  after_native="$(to_native_path "$2")"
  diff_native="$(to_native_path "$3")"
  node -e '
    const fs = require("fs");
    const [beforePath, afterPath, diffPath] = process.argv.slice(1);
    function parse(p) {
      const m = new Map();
      const txt = fs.readFileSync(p, "utf8");
      for (const line of txt.split("\n")) {
        if (!line) continue;
        const parts = line.split("\t");
        if (parts.length !== 3 || !parts[0] || !parts[1] || !parts[2]) {
          throw new Error("快照格式无效：" + p);
        }
        const key = parts[0];
        JSON.parse(key);
        const val = parts[1] + "\t" + parts[2];
        m.set(key, val);
      }
      return m;
    }
    try {
      const b = parse(beforePath);
      const a = parse(afterPath);
      const changes = [];
      for (const [k, v] of a.entries()) {
        const name = JSON.parse(k);
        if (!b.has(k)) changes.push("A\t" + name);
        else if (b.get(k) !== v) changes.push("M\t" + name);
      }
      for (const k of b.keys()) {
        if (!a.has(k)) {
          changes.push("D\t" + JSON.parse(k));
        }
      }
      changes.sort();
      if (changes.length > 0) {
        const tmp = diffPath + ".tmp." + process.pid;
        try {
          fs.writeFileSync(tmp, changes.join("\n") + "\n", "utf8");
          fs.renameSync(tmp, diffPath);
        } catch (e) {
          try { fs.unlinkSync(tmp); } catch (_) {}
          throw e;
        }
        process.exit(10);
      }
      try { fs.unlinkSync(diffPath); } catch (e) {
        if (e && e.code !== "ENOENT") throw e;
      }
      process.exit(0);
    } catch (e) {
      console.error("工作区快照对比失败：" + e.message);
      process.exit(2);
    }
  ' "$before_native" "$after_native" "$diff_native"
}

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
export -f now_ts
export -f take_cleanup_lock

# 目录锁：保护 Command Code ~/.commandcode/config.json 并发读写
acquire_dir_lock() {
  local lock="$1"
  local cleanup_lock="$1.cleanup"
  local self_pid="${BASHPID:-$$}"
  local tries=0
  local missing_pid_tries=0
  local lock_pid=""

  while ! mkdir "$lock" 2>/dev/null; do
    if [ -f "$lock/pid" ]; then
      lock_pid="$(read_trimmed "$lock/pid" || true)"
      case "$lock_pid" in
        ""|*[!0-9]*)
          missing_pid_tries=$((missing_pid_tries + 1))
          ;;
        *)
          missing_pid_tries=0
          if ! kill -0 "$lock_pid" 2>/dev/null; then
            if take_cleanup_lock "$cleanup_lock"; then
              lock_pid="$(read_trimmed "$lock/pid" || true)"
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

    if [ "$missing_pid_tries" -ge 30 ]; then
      if take_cleanup_lock "$cleanup_lock"; then
        lock_pid="$(read_trimmed "$lock/pid" || true)"
        if [ ! -f "$lock/pid" ] || { [ -n "$lock_pid" ] && ! kill -0 "$lock_pid" 2>/dev/null; }; then
          rm -rf "$lock" 2>/dev/null || true
        fi
        rmdir "$cleanup_lock" 2>/dev/null || true
        missing_pid_tries=0
        continue
      fi
    fi

    tries=$((tries + 1))
    if [ "$tries" -ge "$LOCK_TRIES" ]; then
      echo "获取锁超时：$lock" >&2
      return 1
    fi
    sleep 0.1
  done

  if ! printf '%s\n' "$self_pid" > "$lock/pid" 2>/dev/null; then
    rm -rf "$lock" 2>/dev/null || true
    echo "写入锁 PID 失败：$lock" >&2
    return 1
  fi
  return 0
}
export -f acquire_dir_lock

release_dir_lock() {
  local lock="$1"
  local self_pid="${BASHPID:-$$}"
  local lock_pid=""
  [ -d "$lock" ] || return 0
  lock_pid="$(read_trimmed "$lock/pid" || true)"
  if [ "$lock_pid" = "$self_pid" ]; then
    rm -rf "$lock" 2>/dev/null || true
  fi
}
export -f release_dir_lock
export -f read_trimmed
export -f to_native_path

cc_model_key() {
  printf '%s' "$1" | od -An -tx1 | tr -d ' \n'
}
export -f cc_model_key

# 清理指定模型下已死亡的并发持有者，返回剩余活跃持有者数量
cc_prune_owners() {
  local owner_dir="$1"
  local alive=0 f wpid
  [ -d "$owner_dir" ] || { echo 0; return 0; }
  for f in "$owner_dir"/*; do
    [ -e "$f" ] || continue
    wpid="$(read_trimmed "$f" || true)"
    case "$wpid" in
      ""|*[!0-9]*)
        rm -f "$f"
        ;;
      *)
        if kill -0 "$wpid" 2>/dev/null; then
          alive=$((alive + 1))
        else
          rm -f "$f"
        fi
        ;;
    esac
  done
  echo "$alive"
}
export -f cc_prune_owners

# 使用已保存的原值文件恢复 ~/.commandcode/config.json；失败时保留原值文件并写入错误状态
cc_restore_from_orig() {
  local cc_dir="$1" model="$2" orig_file="$3" error_file="$4" log_file="${5:-}"
  [ -f "$orig_file" ] || return 0
  local cfg_file="$cc_dir/config.json"
  local error_dir="${error_file%/*}"
  local old_val="" err_msg=""
  old_val="$(cat "$orig_file" 2>/dev/null || true)"
  if [ -z "$old_val" ]; then
    err_msg="还原 Command Code 配置失败（模型：$model）：原值文件为空（$orig_file）"
    mkdir -p "$error_dir" 2>/dev/null || true
    printf '%s\n' "$err_msg" > "$error_file" 2>/dev/null || true
    [ -n "$log_file" ] && printf '%s\n' "$err_msg" >> "$log_file" 2>/dev/null || true
    echo "$err_msg" >&2
    return 1
  fi

  if [ -f "$cfg_file" ] || [ "$old_val" != "__MISSING__" ]; then
    local cfg_native node_out="" rc=0
    cfg_native="$(to_native_path "$cfg_file")"
    node_out="$(node -e '
      const fs = require("fs");
      const [f, m, v] = process.argv.slice(1);
      const tmp = f + ".tmp." + process.pid;
      try {
        let c = {};
        if (fs.existsSync(f)) {
          c = JSON.parse(fs.readFileSync(f, "utf8"));
        }
        if (v === "__MISSING__") {
          if (c.reasoningEffort && typeof c.reasoningEffort === "object") {
            delete c.reasoningEffort[m];
          }
        } else {
          c.reasoningEffort = (c.reasoningEffort && typeof c.reasoningEffort === "object") ? c.reasoningEffort : {};
          c.reasoningEffort[m] = v;
        }
        fs.writeFileSync(tmp, JSON.stringify(c, null, 2) + "\n", "utf8");
        fs.renameSync(tmp, f);
      } catch (e) {
        try { fs.unlinkSync(tmp); } catch (_) {}
        console.error("还原 Command Code effort 失败：" + e.message);
        process.exit(1);
      }
    ' "$cfg_native" "$model" "$old_val" 2>&1)" || rc=$?
    if [ "$rc" -ne 0 ]; then
      err_msg="还原 Command Code 配置失败（模型：$model）：${node_out:-未知错误}"
      mkdir -p "$error_dir" 2>/dev/null || true
      printf '%s\n' "$err_msg" > "$error_file" 2>/dev/null || true
      [ -n "$log_file" ] && printf '%s\n' "$err_msg" >> "$log_file" 2>/dev/null || true
      echo "$err_msg" >&2
      return 1
    fi
  fi

  rm -f "$orig_file"
  return 0
}
export -f cc_restore_from_orig

# 在锁保护下注销当前任务的 Command Code effort 占用；最后一个活跃者负责还原 config.json
cc_release_and_restore() {
  local cc_dir="$1" model="$2" task_id="$3" log_file="${4:-}"
  [ -n "$cc_dir" ] && [ -n "$model" ] || return 0
  local lock="$cc_dir/.agent-run-cc.lock"
  local key owner_dir orig_file error_file alive rc=0
  key="$(cc_model_key "$model")"
  owner_dir="$cc_dir/.agent-run-cc-owners/$key"
  orig_file="$cc_dir/.agent-run-cc-orig/$key"
  error_file="$cc_dir/.agent-run-cc-errors/$key"

  acquire_dir_lock "$lock" || return 1
  rm -f "$owner_dir/$task_id"
  alive="$(cc_prune_owners "$owner_dir")"
  if [ "$alive" -eq 0 ] && [ -f "$orig_file" ]; then
    cc_restore_from_orig "$cc_dir" "$model" "$orig_file" "$error_file" "$log_file" || rc=$?
    rmdir "$owner_dir" 2>/dev/null || true
  fi
  release_dir_lock "$lock"
  return "$rc"
}
export -f cc_release_and_restore

collect_msys_tree() {
  local root_pid="$1"
  [ -n "$root_pid" ] || return 0
  if [ -d "/proc" ] && command -v awk >/dev/null 2>&1; then
    awk -v root="$root_pid" '
      FNR == 1 {
        p = FILENAME
        sub(/^\/proc\//, "", p)
        sub(/\/ppid$/, "", p)
        pp = $1
        children[pp] = (children[pp] ? children[pp] " " p : p)
      }
      END {
        q[1] = root
        seen[root] = 1
        head = 1; tail = 1
        while (head <= tail) {
          cur = q[head++]
          print cur
          n = split(children[cur], arr, " ")
          for (i = 1; i <= n; i++) {
            ch = arr[i]
            if (ch != "" && !(ch in seen)) {
              seen[ch] = 1
              q[++tail] = ch
            }
          }
        }
      }
    ' /proc/[0-9]*/ppid 2>/dev/null || printf '%s\n' "$root_pid"
  else
    printf '%s\n' "$root_pid"
  fi
}

# PID 列表经环境变量 AGENT_RUN_WIN_PIDS 传给 PowerShell：-Command 之后的参数会被拼进脚本文本，不能用 $args
collect_win_tree() {
  [ "$#" -gt 0 ] || return 0
  if command -v powershell >/dev/null 2>&1; then
    AGENT_RUN_WIN_PIDS="$*" powershell -NoProfile -Command '
      $roots = @(($env:AGENT_RUN_WIN_PIDS -split " ") | Where-Object { $_ -match "^\d+$" } | ForEach-Object { [int]$_ })
      if ($roots.Count -eq 0) { exit 0 }
      $procs = Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Select-Object ProcessId, ParentProcessId
      $byParent = @{}
      foreach ($p in $procs) {
        $pp = [int]$p.ParentProcessId
        if (-not $byParent.ContainsKey($pp)) { $byParent[$pp] = @() }
        $byParent[$pp] += [int]$p.ProcessId
      }
      $seen = New-Object "System.Collections.Generic.HashSet[int]"
      $q = New-Object "System.Collections.Generic.Queue[int]"
      foreach ($r in $roots) { if ($seen.Add($r)) { $q.Enqueue($r) } }
      while ($q.Count -gt 0) {
        $cur = $q.Dequeue()
        if ($byParent.ContainsKey($cur)) {
          foreach ($ch in $byParent[$cur]) {
            if ($seen.Add($ch)) { $q.Enqueue($ch) }
          }
        }
      }
      $seen | ForEach-Object { $_ }
    ' 2>/dev/null || printf '%s\n' "$@"
  else
    printf '%s\n' "$@"
  fi
}

any_winpid_alive() {
  [ "$#" -gt 0 ] || return 1
  if command -v powershell >/dev/null 2>&1; then
    local alive_out
    alive_out="$(AGENT_RUN_WIN_PIDS="$*" powershell -NoProfile -Command '
      $ids = @(($env:AGENT_RUN_WIN_PIDS -split " ") | Where-Object { $_ -match "^\d+$" } | ForEach-Object { [int]$_ })
      if ($ids.Count -eq 0) { exit 0 }
      $p = Get-Process -Id $ids -ErrorAction SilentlyContinue
      if ($p) { $p | ForEach-Object { $_.Id } }
    ' 2>/dev/null || true)"
    [ -n "${alive_out//[$'\r\n ']/}" ]
    return $?
  fi
  return 1
}

kill_pid_tree() {
  local pid="$1"
  [ -n "$pid" ] || return 0
  local descendants="" p="" winpid=""
  local winpids=()
  descendants="$(collect_msys_tree "$pid")"
  for p in $descendants; do
    if [ -r "/proc/$p/winpid" ]; then
      winpid="$(read_trimmed "/proc/$p/winpid" || true)"
      [ -n "$winpid" ] && winpids+=("$winpid")
    fi
  done
  for winpid in "${winpids[@]:-}"; do
    [ -n "$winpid" ] || continue
    if command -v taskkill >/dev/null 2>&1; then
      taskkill //F //T //PID "$winpid" > /dev/null 2>&1 || true
    fi
  done
  for p in $descendants; do
    [ -n "$p" ] && kill "$p" 2>/dev/null || true
  done
}

is_pid_alive() {
  local pid="$1"
  [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null
}

write_status_atomic() {
  local dir="$1" code="$2"
  printf '%s\n' "$code" > "$dir/status.tmp" && mv -f "$dir/status.tmp" "$dir/status"
}
export -f write_status_atomic

record_cleanup_targets() {
  local dir="$1"
  local wpid="" pid="" w_win="" p_win="" p=""
  local msys_list=() win_roots=()

  wpid="$(read_trimmed "$dir/worker-pid" || true)"
  pid="$(read_trimmed "$dir/pid" || true)"
  w_win="$(read_trimmed "$dir/worker-winpid" || true)"
  p_win="$(read_trimmed "$dir/winpid" || true)"

  [ -n "$w_win" ] && win_roots+=("$w_win")
  [ -n "$p_win" ] && win_roots+=("$p_win")
  if [ -n "$wpid" ] && [ -r "/proc/$wpid/winpid" ]; then
    w_win="$(read_trimmed "/proc/$wpid/winpid" || true)"
    [ -n "$w_win" ] && win_roots+=("$w_win")
  fi
  if [ -n "$pid" ] && [ -r "/proc/$pid/winpid" ]; then
    p_win="$(read_trimmed "/proc/$pid/winpid" || true)"
    [ -n "$p_win" ] && win_roots+=("$p_win")
  fi

  for p in $([ -n "$wpid" ] && collect_msys_tree "$wpid") $([ -n "$pid" ] && collect_msys_tree "$pid"); do
    [ -n "$p" ] || continue
    msys_list+=("$p")
    if [ -r "/proc/$p/winpid" ]; then
      local wp
      wp="$(read_trimmed "/proc/$p/winpid" || true)"
      [ -n "$wp" ] && win_roots+=("$wp")
    fi
  done

  {
    [ -f "$dir/cleanup-pids" ] && cat "$dir/cleanup-pids"
    printf '%s\n' "${msys_list[@]:-}"
  } | grep -E '^[0-9]+$' | sort -u > "$dir/cleanup-pids.tmp" && mv -f "$dir/cleanup-pids.tmp" "$dir/cleanup-pids"

  {
    [ -f "$dir/cleanup-winpids" ] && cat "$dir/cleanup-winpids"
    if [ "${#win_roots[@]}" -gt 0 ]; then
      collect_win_tree "${win_roots[@]}"
    fi
  } | grep -E '^[0-9]+$' | sort -u > "$dir/cleanup-winpids.tmp" && mv -f "$dir/cleanup-winpids.tmp" "$dir/cleanup-winpids"
}

all_cleanup_targets_dead() {
  local dir="$1"
  local p="" wpid="" pid=""
  wpid="$(read_trimmed "$dir/worker-pid" || true)"
  pid="$(read_trimmed "$dir/pid" || true)"
  is_pid_alive "$wpid" && return 1
  is_pid_alive "$pid" && return 1

  if [ -f "$dir/cleanup-pids" ]; then
    while IFS= read -r p; do
      p="$(strip_cr "$p")"
      [ -n "$p" ] || continue
      is_pid_alive "$p" && return 1
    done < "$dir/cleanup-pids"
  fi

  if [ -f "$dir/cleanup-winpids" ]; then
    local win_ids=()
    while IFS= read -r p; do
      p="$(strip_cr "$p")"
      [ -n "$p" ] || continue
      win_ids+=("$p")
    done < "$dir/cleanup-winpids"
    if [ "${#win_ids[@]}" -gt 0 ] && any_winpid_alive "${win_ids[@]}"; then
      return 1
    fi
  fi
  return 0
}

handle_timeout_cleanup() {
  local dir="$1" id="$2"
  local runs_dir="${dir%/*}"
  local task_lock="$runs_dir/.locks/$id.lock"
  local pid="" wpid="" tries=0 tool="" model="" cc_dir="" wp=""
  mkdir -p "$runs_dir/.locks"
  acquire_dir_lock "$task_lock" || return 1
  trap 'release_dir_lock "$task_lock"' EXIT INT TERM HUP

  if [ -f "$dir/status" ] && [ ! -f "$dir/timeout" ] && [ ! -f "$dir/cleanup-failed" ]; then
    release_dir_lock "$task_lock"
    trap - EXIT INT TERM HUP
    return 0
  fi

  touch "$dir/timeout"
  record_cleanup_targets "$dir"

  local worker_winpid=""
  worker_winpid="$(read_trimmed "$dir/worker-winpid" || true)"
  pid="$(read_trimmed "$dir/pid" || true)"
  kill_pid_tree "$pid"

  local half_tries=$((CLEANUP_TRIES / 2))
  while [ "$tries" -lt "$CLEANUP_TRIES" ]; do
    wpid="$(read_trimmed "$dir/worker-pid" || true)"
    pid="$(read_trimmed "$dir/pid" || true)"
    if ! is_pid_alive "$wpid" && ! is_pid_alive "$pid"; then
      if all_cleanup_targets_dead "$dir"; then
        break
      fi
    fi
    if [ $((tries % 5)) -eq 0 ] && is_pid_alive "$pid"; then
      kill_pid_tree "$pid"
    fi
    if [ "$tries" -ge "$half_tries" ] && [ $(((tries - half_tries) % 5)) -eq 0 ] && is_pid_alive "$wpid"; then
      kill_pid_tree "$wpid"
    fi
    if [ $((tries % 10)) -eq 0 ] && [ -f "$dir/cleanup-winpids" ] && command -v taskkill >/dev/null 2>&1; then
      while IFS= read -r wp; do
        wp="$(strip_cr "$wp")"
        [ -n "$wp" ] || continue
        if [ "$tries" -lt "$half_tries" ] && [ -n "$worker_winpid" ] && [ "$wp" = "$worker_winpid" ]; then
          continue
        fi
        taskkill //F //T //PID "$wp" > /dev/null 2>&1 || true
      done < "$dir/cleanup-winpids"
    fi
    sleep 0.1
    tries=$((tries + 1))
  done

  wpid="$(read_trimmed "$dir/worker-pid" || true)"
  if is_pid_alive "$wpid"; then
    kill_pid_tree "$wpid"
    sleep 0.1
  fi

  if ! all_cleanup_targets_dead "$dir"; then
    now_ts > "$dir/cleanup-failed"
    if ! grep -q "超时清理失败：" "$dir/log.txt" 2>/dev/null; then
      echo "超时清理失败：仍有残留进程未能确认退出（worker-pid=$wpid pid=$pid）" >> "$dir/log.txt"
    fi
    release_dir_lock "$task_lock"
    trap - EXIT INT TERM HUP
    return 1
  fi

  rm -f "$dir/cleanup-failed" "$dir/cleanup-pids" "$dir/cleanup-winpids"
  if ! grep -q "运行超时" "$dir/log.txt" 2>/dev/null; then
    echo "运行超时（超过 $MAX_SECONDS 秒），已确认进程树退出" >> "$dir/log.txt"
  fi
  if [ ! -f "$dir/status" ]; then
    local cc_rc=0 final_code=143
    tool="$(read_trimmed "$dir/tool" || true)"
    model="$(read_trimmed "$dir/model" || true)"
    if [ "$tool" = "commandcode" ] && [ -n "$model" ]; then
      local home_dir
      home_dir="$(resolve_home)"
      [ -n "$home_dir" ] && cc_dir="$home_dir/.commandcode"
      if [ -n "$cc_dir" ]; then
        cc_release_and_restore "$cc_dir" "$model" "$id" "$dir/log.txt" || cc_rc=$?
      fi
    fi
    # 配置还原失败时状态为 5（与 wait 的 DONE 5 一致），不发布 TIMEOUT
    [ "$cc_rc" -eq 0 ] || final_code=5
    write_status_atomic "$dir" "$final_code"
  fi
  release_dir_lock "$task_lock"
  trap - EXIT INT TERM HUP
  return 0
}

cmd="${1:-}"
[ -n "$cmd" ] || usage

root="$(git rev-parse --show-toplevel 2>/dev/null)" || { echo "当前目录不在 git 仓库中" >&2; exit 2; }
runs="$root/.claude/agent-runs"

case "$cmd" in
  start)
    tool="${2:-}"; id="${3:-}"; perm="${4:-}"; model="${5:-}"; effort="${6:-}"
    case "$tool" in qoder|codebuddy|commandcode|pi|agy) ;; *) usage ;; esac
    case "$perm" in workspace-write|read-only) ;; *) usage ;; esac
    [ -n "$model" ] && [ -n "$effort" ] || usage
    check_id "$id"
    dir="$runs/$id"
    home_dir="$(resolve_home)"
    userprofile_posix=""
    [ -n "${USERPROFILE:-}" ] && userprofile_posix="$(to_posix_path "$USERPROFILE")"

    case "$tool" in
      qoder)
        exe="$(command -v qoderclicn 2>/dev/null || true)"
        [ -n "$exe" ] || exe="$home_dir/.qoder-cn/bin/qoderclicn/qoderclicn.exe"
        [ -x "$exe" ] || [ -z "$userprofile_posix" ] || exe="$userprofile_posix/.qoder-cn/bin/qoderclicn/qoderclicn.exe"
        [ -x "$exe" ] || { echo "未找到 qoderclicn，请先安装 Qoder CLI CN" >&2; exit 3; }
        qoder_root="$(to_native_path "$root")"
        args=(-p -m "$model" --reasoning-effort "$effort" -w "$qoder_root" --no-session-persistence
              --permission-mode bypass_permissions)
        [ "$perm" = "read-only" ] && args+=(--disallowed-tools Edit --disallowed-tools Write --disallowed-tools NotebookEdit)
        ;;
      codebuddy)
        exe="$(command -v codebuddy 2>/dev/null || true)"
        [ -x "$exe" ] || { echo "未找到 codebuddy 命令" >&2; exit 3; }
        args=(-p --model "$model" --effort "$effort" --permission-mode bypassPermissions --no-session-persistence)
        [ "$perm" = "read-only" ] && args+=(--tools "Read,Glob,Grep,Bash,PowerShell")
        ;;
      commandcode)
        exe="$(command -v commandcode 2>/dev/null || true)"
        [ -x "$exe" ] || { echo "未找到 commandcode 命令" >&2; exit 3; }
        args=(-p -m "$model" --effort "$effort" -t --skip-onboarding --no-auto-update --yolo --no-session)
        ;;
      pi)
        exe="$(command -v pi 2>/dev/null || true)"
        [ -x "$exe" ] || { echo "未找到 pi 命令" >&2; exit 3; }
        args=(-p --model "$model" --thinking "$effort" --no-session)
        [ "$perm" = "read-only" ] && args+=(--exclude-tools edit,write)
        ;;
      agy)
        exe="$(command -v agy 2>/dev/null || true)"
        [ -n "$exe" ] || exe="$home_dir/AppData/Local/agy/bin/agy.exe"
        [ -x "$exe" ] || [ -z "$userprofile_posix" ] || exe="$userprofile_posix/AppData/Local/agy/bin/agy.exe"
        [ -x "$exe" ] || { echo "未找到 agy，请先安装 agy CLI 或将其加入 PATH" >&2; exit 3; }
        mode=accept-edits
        [ "$perm" = "read-only" ] && mode=plan
        args=(--model "$model" --effort "$effort" --output-format text --mode "$mode" --dangerously-skip-permissions)
        ;;
    esac

    [ -f "$dir/prompt.md" ] || { echo "指令文件不存在：$dir/prompt.md" >&2; exit 2; }
    grep -q '[^[:space:]]' "$dir/prompt.md" || { echo "指令文件为空：$dir/prompt.md" >&2; exit 2; }

    mkdir -p "$runs/.locks"
    task_lock="$runs/.locks/$id.lock"
    held_task_lock=""
    held_cc_lock=""
    cleanup_start_locks() {
      [ -n "$held_cc_lock" ] && release_dir_lock "$held_cc_lock"
      [ -n "$held_task_lock" ] && release_dir_lock "$held_task_lock"
    }
    acquire_dir_lock "$task_lock" || exit 1
    held_task_lock="$task_lock"
    trap cleanup_start_locks EXIT INT TERM HUP

    if [ -f "$dir/cleanup-failed" ] || { [ -f "$dir/started" ] && [ ! -f "$dir/status" ]; }; then
      old_wpid="$(read_trimmed "$dir/worker-pid" || true)"
      old_pid="$(read_trimmed "$dir/pid" || true)"
      still_alive=0
      if is_pid_alive "$old_wpid" || is_pid_alive "$old_pid"; then
        still_alive=1
      elif [ -f "$dir/cleanup-failed" ] && ! all_cleanup_targets_dead "$dir"; then
        still_alive=1
      fi
      if [ "$still_alive" = "1" ]; then
        if [ -f "$dir/cleanup-failed" ] || [ -f "$dir/timeout" ]; then
          echo "任务超时清理未完成，仍有残留进程，禁止复用任务ID：$id" >&2
        else
          echo "任务仍在运行：$id" >&2
        fi
        exit 2
      fi
      if [ -f "$dir/cleanup-failed" ]; then
        old_tool="$(read_trimmed "$dir/tool" || true)"
        old_model="$(read_trimmed "$dir/model" || true)"
        if [ "$old_tool" = "commandcode" ] && [ -n "$old_model" ] && [ -n "$home_dir" ]; then
          if ! cc_release_and_restore "$home_dir/.commandcode" "$old_model" "$id" ""; then
            echo "前置任务 Command Code 配置还原失败，禁止复用任务ID：$id" >&2
            exit 1
          fi
        fi
      fi
    fi

    # 先完成 Command Code 配置的检查、还原与原值登记，再清理本任务旧状态：拒绝启动时不丢失上一次的结果
    # Command Code 的 --effort 会写回 ~/.commandcode/config.json，加锁记录首个并发任务前的原值
    cc_dir=""
    if [ "$tool" = "commandcode" ]; then
      [ -n "$home_dir" ] || { echo "未找到 HOME 或 USERPROFILE，无法保护 Command Code 配置" >&2; exit 1; }
      cc_dir="$home_dir/.commandcode"
      mkdir -p "$cc_dir" "$cc_dir/.agent-run-cc-orig" "$cc_dir/.agent-run-cc-errors"
      key="$(cc_model_key "$model")"
      owner_dir="$cc_dir/.agent-run-cc-owners/$key"
      orig_file="$cc_dir/.agent-run-cc-orig/$key"
      error_file="$cc_dir/.agent-run-cc-errors/$key"
      cc_lock="$cc_dir/.agent-run-cc.lock"
      acquire_dir_lock "$cc_lock" || exit 1
      held_cc_lock="$cc_lock"
      if [ -f "$error_file" ]; then
        err_detail="$(read_trimmed "$error_file" || true)"
        echo "Command Code 配置存在未清除的还原错误（模型：$model）：${err_detail:-未知错误}；请修复配置并删除 $error_file 后再试" >&2
        exit 1
      fi
      mkdir -p "$owner_dir"
      alive="$(cc_prune_owners "$owner_dir")"
      if [ "$alive" -eq 0 ]; then
        if [ -f "$orig_file" ]; then
          if ! cc_restore_from_orig "$cc_dir" "$model" "$orig_file" "$error_file" ""; then
            echo "发现死亡的最后一个 owner，还原 Command Code 配置失败（模型：$model），已保留原值并写入错误状态，拒绝新任务登记" >&2
            exit 1
          fi
        fi
        if [ -f "$cc_dir/config.json" ]; then
          cfg_native="$(to_native_path "$cc_dir/config.json")"
          old_val="$(node -e '
            const fs = require("fs");
            try {
              const c = JSON.parse(fs.readFileSync(process.argv[1], "utf8"));
              const v = (c.reasoningEffort || {})[process.argv[2]];
              process.stdout.write(v ? String(v) : "__MISSING__");
            } catch (e) {
              console.error("读取 Command Code 配置失败：" + e.message);
              process.exit(1);
            }
          ' "$cfg_native" "$model")" || { echo "读取 Command Code 配置失败，拒绝启动任务" >&2; exit 1; }
        else
          old_val="__MISSING__"
        fi
        printf '%s' "$old_val" > "$orig_file"
      fi
    fi

    [ -f "$runs/.gitignore" ] || printf '*\n' > "$runs/.gitignore"
    rm -f "$dir/result.md" "$dir/log.txt" "$dir/status" "$dir/status.tmp" "$dir/pid" "$dir/winpid" \
          "$dir/worker-pid" "$dir/worker-pid.tmp" "$dir/worker-winpid" "$dir/started" "$dir/started.tmp" \
          "$dir/timeout" "$dir/cleanup-failed" "$dir/cleanup-pids" "$dir/cleanup-pids.tmp" \
          "$dir/cleanup-winpids" "$dir/cleanup-winpids.tmp" "$dir/fp-before" "$dir/fp-after" \
          "$dir/modified-files" "$dir/tool" "$dir/perm" "$dir/model" "$dir/effort"
    printf '%s\n' "$tool" > "$dir/tool"
    printf '%s\n' "$perm" > "$dir/perm"
    printf '%s\n' "$model" > "$dir/model"
    printf '%s\n' "$effort" > "$dir/effort"

    if [ "$perm" = "read-only" ]; then
      if ! snapshot_write "$root" "$dir/fp-before"; then
        echo "生成工作区快照失败：$root" >&2
        exit 1
      fi
    fi

    now_ts > "$dir/started.tmp" && mv -f "$dir/started.tmp" "$dir/started"
    nohup bash -c '
      root="$1"; dir="$2"; tool="$3"; model="$4"; id="$5"; cc_dir="$6"; exe="$7"; shift 7
      self_pid="${BASHPID:-$$}"
      printf "%s\n" "$self_pid" > "$dir/worker-pid.tmp" && mv -f "$dir/worker-pid.tmp" "$dir/worker-pid"
      if [ -r "/proc/$self_pid/winpid" ]; then
        read_trimmed "/proc/$self_pid/winpid" > "$dir/worker-winpid" 2>/dev/null || true
      fi
      cleanup_worker() {
        local exit_code="$1"
        if [ -f "$dir/timeout" ]; then
          return 0
        fi
        if [ -n "$cc_dir" ]; then
          if ! cc_release_and_restore "$cc_dir" "$model" "$id" "$dir/log.txt"; then
            exit_code=5
          fi
        fi
        if [ ! -f "$dir/status" ]; then
          write_status_atomic "$dir" "$exit_code"
        fi
      }
      trap "cleanup_worker 143; exit 143" INT TERM HUP
      trap "cleanup_worker 1" EXIT

      if ! cd "$root"; then
        echo "无法进入工作目录：$root" >> "$dir/log.txt"
        cleanup_worker 2
        trap - EXIT INT TERM HUP
        exit 2
      fi
      "$exe" "$@" < "$dir/prompt.md" > "$dir/result.md" 2> "$dir/log.txt" &
      child_pid="$!"
      printf "%s\n" "$child_pid" > "$dir/pid"
      if [ -r "/proc/$child_pid/winpid" ]; then
        read_trimmed "/proc/$child_pid/winpid" > "$dir/winpid" 2>/dev/null || true
      fi
      wait "$child_pid"
      code=$?
      if [ "$code" = "0" ] && ! grep -q "[^[:space:]]" "$dir/result.md" 2>/dev/null; then
        echo "$tool 无输出，视为运行失败" >> "$dir/log.txt"
        code=3
      fi
      cleanup_worker "$code"
      trap - EXIT INT TERM HUP
    ' agent-run "$root" "$dir" "$tool" "$model" "$id" "$cc_dir" "$exe" "${args[@]}" > /dev/null 2>&1 &
    worker_pid="$!"
    printf '%s\n' "$worker_pid" > "$dir/worker-pid.tmp" && mv -f "$dir/worker-pid.tmp" "$dir/worker-pid"
    if [ -r "/proc/$worker_pid/winpid" ]; then
      read_trimmed "/proc/$worker_pid/winpid" > "$dir/worker-winpid" 2>/dev/null || true
    fi

    if [ "$tool" = "commandcode" ]; then
      printf '%s\n' "$worker_pid" > "$owner_dir/$id"
      release_dir_lock "$cc_lock"
      held_cc_lock=""
    fi
    release_dir_lock "$task_lock"
    held_task_lock=""
    trap - EXIT INT TERM HUP
    echo "STARTED $id"
    ;;
  wait)
    id="${2:-}"
    check_id "$id"
    dir="$runs/$id"
    [ -f "$dir/started" ] || { echo "任务未启动：$id" >&2; exit 2; }
    waited=0
    did_cleanup=0
    cleanup_rc=0
    while [ ! -f "$dir/status" ] && [ "$waited" -lt "$WAIT_SECONDS" ]; do
      if [ -f "$dir/cleanup-failed" ] || [ -f "$dir/timeout" ]; then
        did_cleanup=1
        cleanup_rc=0
        handle_timeout_cleanup "$dir" "$id" || cleanup_rc=$?
        break
      fi
      started_ts="$(read_trimmed "$dir/started" || true)"
      if [ -n "$started_ts" ] && [ $(( $(now_ts) - started_ts )) -ge "$MAX_SECONDS" ]; then
        did_cleanup=1
        cleanup_rc=0
        handle_timeout_cleanup "$dir" "$id" || cleanup_rc=$?
        break
      fi
      wpid="$(read_trimmed "$dir/worker-pid" || true)"
      pid="$(read_trimmed "$dir/pid" || true)"
      if [ -n "$wpid" ] && ! is_pid_alive "$wpid"; then
        mkdir -p "$runs/.locks"
        task_lock="$runs/.locks/$id.lock"
        if acquire_dir_lock "$task_lock"; then
          trap 'release_dir_lock "$task_lock"' EXIT INT TERM HUP
          if [ ! -f "$dir/status" ] && [ ! -f "$dir/timeout" ] && [ ! -f "$dir/cleanup-failed" ]; then
            is_pid_alive "$pid" && kill_pid_tree "$pid"
            echo "后台进程已异常退出（未写入 status）" >> "$dir/log.txt"
            tool="$(read_trimmed "$dir/tool" || true)"
            model="$(read_trimmed "$dir/model" || true)"
            dead_code=137
            if [ "$tool" = "commandcode" ] && [ -n "$model" ]; then
              home_dir="$(resolve_home)"
              if [ -n "$home_dir" ] && ! cc_release_and_restore "$home_dir/.commandcode" "$model" "$id" "$dir/log.txt"; then
                dead_code=5
              fi
            fi
            write_status_atomic "$dir" "$dead_code"
          fi
          release_dir_lock "$task_lock"
          trap - EXIT INT TERM HUP
          break
        fi
      fi
      step="$POLL_INTERVAL"
      rem=$((WAIT_SECONDS - waited))
      [ "$rem" -lt "$step" ] && step="$rem"
      sleep "$step"
      waited=$((waited + step))
    done

    status_code=""
    if [ -f "$dir/status" ] && [ ! -f "$dir/cleanup-failed" ]; then
      status_code="$(read_trimmed "$dir/status" || true)"
    fi
    if [ "$status_code" = "5" ]; then
      # Command Code 配置还原失败优先于其他结果（含超时清理中的还原失败），不报告为 TIMEOUT 或 QUOTA
      echo "DONE 5"
    elif [ -f "$dir/cleanup-failed" ] || [ -f "$dir/timeout" ]; then
      if [ "$did_cleanup" -eq 0 ] && { [ -f "$dir/cleanup-failed" ] || [ ! -f "$dir/status" ]; }; then
        cleanup_rc=0
        handle_timeout_cleanup "$dir" "$id" || cleanup_rc=$?
      fi
      if [ "$cleanup_rc" -eq 0 ] && [ -f "$dir/status" ] && [ ! -f "$dir/cleanup-failed" ]; then
        if [ "$(read_trimmed "$dir/status" || true)" = "5" ]; then
          echo "DONE 5"
        else
          echo "TIMEOUT"
        fi
      else
        echo "CLEANUP_FAILED"
      fi
    elif [ -f "$dir/status" ]; then
      code="$(read_trimmed "$dir/status" || true)"
      [ -n "$code" ] || code="1"
      tool="$(read_trimmed "$dir/tool" || true)"
      if { [ "$code" != "0" ] || [ ! -s "$dir/result.md" ]; } && { tail -n 50 "$dir/log.txt" 2>/dev/null; tail -n 20 "$dir/result.md" 2>/dev/null; } \
           | grep -Eiq "$QUOTA_PATTERN"; then
        echo "QUOTA $tool"
      elif [ -f "$dir/fp-before" ]; then
        if [ -f "$dir/fp-after" ] || snapshot_write "$root" "$dir/fp-after" >> "$dir/log.txt" 2>&1; then
          diff_rc=0
          snapshot_diff "$dir/fp-before" "$dir/fp-after" "$dir/modified-files" >> "$dir/log.txt" 2>&1 || diff_rc=$?
          if [ "$diff_rc" -eq 0 ]; then
            echo "DONE $code"
          elif [ "$diff_rc" -eq 10 ]; then
            if ! grep -q "read-only 检测到工作区变化：" "$dir/log.txt" 2>/dev/null; then
              {
                echo "read-only 检测到工作区变化："
                cat "$dir/modified-files"
              } >> "$dir/log.txt"
            fi
            echo "MODIFIED $code"
          else
            if ! grep -q "工作区快照对比失败" "$dir/log.txt" 2>/dev/null; then
              echo "工作区快照对比失败（比较退出码：$diff_rc，原工具退出码：$code）" >> "$dir/log.txt"
            fi
            echo "DONE 4"
          fi
        else
          if ! grep -q "生成运行后工作区快照失败" "$dir/log.txt" 2>/dev/null; then
            echo "生成运行后工作区快照失败（原工具退出码：$code）" >> "$dir/log.txt"
          fi
          echo "DONE 4"
        fi
      else
        echo "DONE $code"
      fi
    else
      echo "RUNNING"
    fi
    ;;
  *)
    usage
    ;;
esac
