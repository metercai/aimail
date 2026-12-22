#!/usr/bin/env bash
# L3 闭合检测点（C0–C13）的**唯一实现**。
#
# 每个宿主的 journey 只负责"采集事实"（宿主自己的命令、路径、日志），判定与汇总全部走这里：
#   · 同一套检测点、同一套判定语义、同一张汇总表，覆盖所有宿主；
#   · 未实现的检测点不会静默通过 —— 必填项缺记录 = FAIL(MISSING)；
#   · 新宿主接入只需提供 host hook（见 docs/new-host-adaptation-checklist.md）。
#
# 用法（journey 内）：
#   . "$(dirname "${BASH_SOURCE[0]}")/lib/checkpoints.sh"
#   l3cp_begin "<host>"
#   l3cp_pass C4 "host=openclaw kind=node"      # 或 l3cp_fail C4 "…" / l3cp_skip C4 "原因"
#   l3cp_report                                  # 打印汇总表；有 FAIL/MISSING 则返回 1
#
# 注意：**不使用关联数组**（macOS runner 自带 bash 3.2，`declare -A` 会直接崩）。
# 记录格式：每行 "<id>|<state>|<detail>"，state ∈ PASS/FAIL/SKIP。

L3CP_LIB_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
L3CP_IDS="C0 C1 C2 C3 C4 C5 C6 C7 C8 C9 C10 C11 C12 C13"
L3CP_REC_FILE="${L3CP_REC_FILE:-$(mktemp "${TMPDIR:-/tmp}/l3cp.XXXXXX")}"
L3CP_HOST=""

l3cp_title() {
  case "$1" in
    C0)  echo "环境干净：无插件/无绑定/宿主可运行/LLM 可答" ;;
    C1)  echo "申请地址并拿到有效激活 prompt（preflight 通过）" ;;
    C2)  echo "激活 prompt 原文注入且 agent 真实跑了一轮" ;;
    C3)  echo "云端被请求：gateway 记录 agent_setup_bootstrap" ;;
    C4)  echo "宿主探测：脚本自写 host=<预期>" ;;
    C5)  echo "安装落盘：包在盘上且版本 == registry latest" ;;
    C6)  echo "注册/加载：宿主注册表列出插件且工具已注册" ;;
    C7)  echo "重启语义：夹具重启后工具可见" ;;
    C8)  echo "绑定：aimail_address(bind) 成功、绑定落盘、ownership 存在" ;;
    C9)  echo "拉取通道：首次成功 pull / streams >= 1" ;;
    C10) echo "welcome 入站进入 agent 会话" ;;
    C11) echo "校准：role prompt 注入并由 send_mail 回复" ;;
    C12) echo "批准：安全员批准、身份卡+签名生效、agent 收到通知" ;;
    C13) echo "完整性：未读夹具仓库、安装归属可证" ;;
    *)   echo "(unknown)" ;;
  esac
}

l3cp_begin() {
  L3CP_HOST="${1:-unknown}"
  : > "$L3CP_REC_FILE"
  printf '\n  [checkpoints] host=%s  (C0–C13)\n' "$L3CP_HOST"
}

_l3cp_known() { case " $L3CP_IDS " in *" $1 "*) return 0 ;; *) return 1 ;; esac; }

# 记录一行（同 id 以最后一次为准：先清掉旧行，再追加）
_l3cp_set() {  # <id> <state> <detail>
  local id="$1" st="$2" detail="$3" tmp
  _l3cp_known "$id" || { printf '  [cp] unknown checkpoint %s\n' "$id" >&2; return 0; }
  # 一行一条记录（detail 含空格），同 id 以最后一次为准
  tmp="$(mktemp "${TMPDIR:-/tmp}/l3cp.XXXXXX")"
  grep -v "^$id|" "$L3CP_REC_FILE" > "$tmp" 2>/dev/null || true
  printf '%s|%s|%s\n' "$id" "$st" "$detail" >> "$tmp"
  mv "$tmp" "$L3CP_REC_FILE"
  case "$st" in
    PASS) printf '  \033[32m✓\033[0m %-4s %s — %s\n' "$id" "$(l3cp_title "$id")" "$detail" ;;
    FAIL) printf '  \033[31m✗\033[0m %-4s %s — %s\n' "$id" "$(l3cp_title "$id")" "$detail" >&2 ;;
    SKIP) printf '  \033[33m⊘\033[0m %-4s %s — SKIP: %s\n' "$id" "$(l3cp_title "$id")" "$detail" ;;
  esac
}

l3cp_pass() { _l3cp_set "$1" PASS "${2:-}"; }
l3cp_fail() { _l3cp_set "$1" FAIL "${2:-}"; return 1; }
l3cp_skip() {
  if [ -z "${2:-}" ]; then l3cp_fail "$1" "skip without a reason is not a skip"; return 1; fi
  _l3cp_set "$1" SKIP "$2"
}

# 某检测点当前状态（空 = 未记录）
l3cp_state() {
  local line
  line="$(grep "^$1|" "$L3CP_REC_FILE" 2>/dev/null | tail -1)"
  case "$line" in
    "") : ;;
    *) printf '%s\n' "$(printf '%s' "${line#*|}" | cut -d'|' -f1)" ;;
  esac
  return 0
}

# 汇总：打印 C0–C13；任何 FAIL 或 MISSING => 返回 1
l3cp_report() {
  local id st failed=0 missing=0 recorded=0 total=0
  printf '\n  ── checkpoints summary (%s) ──\n' "$L3CP_HOST"
  for id in $L3CP_IDS; do
    total=$((total + 1))
    st="$(l3cp_state "$id")"
    case "$st" in
      "")     missing=$((missing + 1)); recorded=$((recorded + 0))
              printf '  \033[31m✗\033[0m %-4s %s — MISSING (未实现或未记录)\n' "$id" "$(l3cp_title "$id")" ;;
      PASS)   recorded=$((recorded + 1))
              printf '  \033[32m✓\033[0m %-4s %s\n' "$id" "$(l3cp_title "$id")" ;;
      FAIL)   recorded=$((recorded + 1)); failed=$((failed + 1))
              printf '  \033[31m✗\033[0m %-4s %s — %s\n' "$id" "$(l3cp_title "$id")" "$(_l3cp_detail "$id")" ;;
      SKIP)   recorded=$((recorded + 1))
              printf '  \033[33m⊘\033[0m %-4s %s — SKIP: %s\n' "$id" "$(l3cp_title "$id")" "$(_l3cp_detail "$id")" ;;
    esac
  done
  printf '  ── %s: %d failed, %d missing, %d/%d recorded ──\n' \
    "$L3CP_HOST" "$failed" "$missing" "$recorded" "$total"
  [ "$failed" -eq 0 ] && [ "$missing" -eq 0 ]
}

_l3cp_detail() {  # <id> -> detail text
  local line
  line="$(grep "^$1|" "$L3CP_REC_FILE" 2>/dev/null | tail -1)"
  [ -n "$line" ] && printf '%s\n' "$(printf '%s' "${line#*|}" | cut -d'|' -f2-)"
  return 0
}

# ── 通用采集器（宿主无关；journey 只需传入事实） ─────────────────────────────

# 找 bootstrap 的落盘 trace：脚本用宿主的 $HOME 写，Windows 上那是 C:\… 而不是 POSIX 的
# /c/…，所以按候选逐个找（实测 openclaw 在 windows 明明打印了 AIMAIL_BOOTSTRAP ok，夹具却说
# "no bootstrap trace"）。
l3cp_find_trace() {
  local c
  for c in "$HOME/.aimail/bootstrap.log" \
           "$(cygpath -u "$HOME" 2>/dev/null || true)/.aimail/bootstrap.log" \
           "$(cygpath -w "$HOME" 2>/dev/null || true)/.aimail/bootstrap.log" \
           "${USERPROFILE:-}/.aimail/bootstrap.log" \
           "$(cygpath -u "${USERPROFILE:-}" 2>/dev/null || true)/.aimail/bootstrap.log" \
           "${HOMEDRIVE:-}${HOMEPATH:-}/.aimail/bootstrap.log"; do
    [ -n "$c" ] && [ -f "$c" ] && { printf '%s\n' "$c"; return 0; }
  done
  find "$HOME" "${USERPROFILE:-/nonexistent}" -maxdepth 4 -path '*/.aimail/bootstrap.log' -type f 2>/dev/null | head -1
}

# C3 + C4：从脚本自己的 trace 读安装与宿主探测结果。$2=期望宿主
l3cp_from_trace() {  # <trace-file> <expected-host>
  local trace="$1" want="$2" line="" got="" ver="" tool=""
  if [ ! -f "$trace" ]; then l3cp_fail C4 "no bootstrap trace at $trace (the installer never ran)"; return 1; fi
  # An L3 matrix runs several hosts concurrently on one Windows user home; they append to the
  # same bootstrap.log (host=hermes and host=openclaw lines observed in the openclaw cell).
  # Judge the line for the expected host, not whichever host finished the install last.
  if [ -n "$want" ]; then
    line="$(grep -E "host=${want}([[:space:]]|$)" "$trace" 2>/dev/null | tail -1)"
  fi
  [ -n "$line" ] || line="$(tail -1 "$trace")"
  case "$line" in
    *status=ok*)   : ;;
    *status=fail*) l3cp_fail C4 "bootstrap reported failure: $line"; return 1 ;;
    *)             l3cp_fail C4 "unrecognised trace line: $line"; return 1 ;;
  esac
  l3cp_pass C3 "installer ran (trace: $line)"
  got="$(printf '%s' "$line" | sed -n 's/.*host=\([^ ]*\).*/\1/p')"
  ver="$(printf '%s' "$line" | sed -n 's/.*version=\([^ ]*\).*/\1/p')"
  tool="$(printf '%s' "$line" | sed -n 's/.*tool=\([^ ]*\).*/\1/p')"
  if [ -n "$want" ] && [ "$got" != "$want" ]; then
    l3cp_fail C4 "detected host=$got but expected $want (the script's detection is the defect)"; return 1
  fi
  l3cp_pass C4 "host=$got${ver:+ kind/version=$ver}"
  return 0
}

# C5：包在盘上 + 版本匹配
l3cp_installed() {  # <want-version> <candidate...>
  local want="$1"; shift
  local p found="" got=""
  for p in "$@"; do
    [ -n "$p" ] && [ -e "$p" ] && { found="$p"; break; }
  done
  if [ -z "$found" ]; then l3cp_fail C5 "no agent-aimail on disk (looked at: $*)"; return 1; fi
  case "$found" in
    *package.json) got="$(node -e 'process.stdout.write(require(process.argv[1]).version)' "$found" 2>/dev/null | head -1)" ;;
    *)             # dist-info dir name: agent_aimail-0.4.9.dist-info -> 0.4.9
                   got="$(printf '%s' "$found" | sed -n 's/.*agent[_-]aimail-\([0-9][^/]*\).*/\1/p' \
                          | sed 's/\.dist-info$//; s/-info$//')" ;;
  esac
  if [ -n "$want" ] && [ -n "$got" ] && [ "$got" != "$want" ]; then
    l3cp_fail C5 "installed $got != registry latest $want"; return 1
  fi
  l3cp_pass C5 "$found${got:+ (version $got)}"
  return 0
}

# C6：宿主注册表 + 工具注册证据
l3cp_registered() {  # <registry-hits> [evidence-file] [pattern]
  local hits="$1" ev="${2:-}" pat="${3:-mail tools}"
  if [ "${hits:-0}" -lt 1 ]; then l3cp_fail C6 "host registry lists 0 aimail entries"; return 1; fi
  if [ -n "$ev" ] && [ -f "$ev" ]; then
    grep -qaE "$pat" "$ev" || { l3cp_fail C6 "registry has the plugin but no '$pat' evidence in $ev"; return 1; }
  fi
  l3cp_pass C6 "registry hits=$hits${ev:+; tools evidence present}"
  return 0
}

# C8：绑定落盘且完整
l3cp_bound() {  # <binding-file>
  local f="$1"
  if [ -z "$f" ] || [ ! -f "$f" ]; then l3cp_fail C8 "no binding file"; return 1; fi
  if ! python3 "$L3CP_LIB_DIR/check_binding.py" "$f" --quiet; then
    l3cp_fail C8 "binding file incomplete (email/DID/provenance/anchor fields): $f"; return 1
  fi
  l3cp_pass C8 "$f"
}

# C9：拉取通道（status.json 或 hub 日志任一）
l3cp_pull() {  # [status-json...] [host-log]  (the last argument may be a log)
  local args=("$@") st="" log="" cand
  log="${args[${#args[@]}-1]:-}"
  for cand in "${args[@]:0:$((${#args[@]}-1))}"; do
    if [ -f "$cand" ]; then st="$cand"; break; fi
  done
  if [ -n "$st" ] && [ -f "$st" ] && python3 -c "import json,sys;d=json.load(open(sys.argv[1]));sys.exit(0 if d.get('mode')=='sse' and (d.get('streams') or []) else 1)" "$st" 2>/dev/null; then
    l3cp_pass C9 "status.json reports streams"; return 0
  fi
  if [ -n "$log" ] && [ -f "$log" ] && grep -qaE 'SSE reconcile: [1-9][0-9]* gateway stream' "$log"; then
    l3cp_pass C9 "hub log reports a stream"; return 0
  fi
  l3cp_fail C9 "no stream evidence (status=${st:-none} log=${log:-none})"
}

# C10：welcome 入站
l3cp_welcome() {  # <count>
  if [ "${1:-0}" -lt 1 ]; then l3cp_fail C10 "no welcome delivered to the agent"; return 1; fi
  l3cp_pass C10 "delivered ($1)"
}

# C12：批准生效
l3cp_approved() {  # <file-or-text> [pattern]
  local ev="$1" pat="${2:-Persona applied}"
  if [ -f "$ev" ]; then
    grep -qa "$pat" "$ev" || { l3cp_fail C12 "no '$pat' evidence in $ev"; return 1; }
  else
    case "$ev" in *"$pat"*) : ;; *) l3cp_fail C12 "no '$pat' evidence"; return 1 ;; esac
  fi
  l3cp_pass C12 "approved ($pat)"
}

# C13：完整性
l3cp_integrity() {  # <leak: 0|1>
  if [ "${1:-1}" != 0 ]; then l3cp_fail C13 "the agent read the L3 repo (open-book run)"; return 1; fi
  l3cp_pass C13 "no harness read; install attribution from the bootstrap trace"
}
