#!/data/data/com.termux/files/usr/bin/bash
# 知微（Acumen）V3 一键安装与平滑升级脚本（Android Termux）
#
# 在线安装（默认版本见下方 DEFAULT_VERSION）：
#   curl -fsSL https://github.com/araea/acumen/releases/latest/download/install.sh | bash
# 离线安装：
#   bash install.sh --offline-dir /path/to/offline-dir
#
# 特点：flock 防并发、sha256 与宿主签名校验、原子替换、失败自动回滚、runit 常驻、
# 开机守护/唤醒锁/电池白名单（无 root 优雅降级）、桌面快捷方式、QQ/微信模块大白话安全配对。

main() (
    set -uo pipefail
    { set +x; } 2>/dev/null
    umask 077

    # ================= 发布常量（新版本只需改这里） =================
    DEFAULT_VERSION="10.0.0"
    DEFAULT_TUF_REPO="https://120.26.241.127/bot-updates/acumen-v3"
    GITHUB_RELEASE_BASE="https://github.com/araea/acumen/releases/download"
    OFFICIAL_REPO="araea/acumen"
    # 内嵌公开信任根公钥（公开信息，仅用于本地核对信任根与验签链，私钥绝不进入脚本或实例）
    read -r -d '' TRUST_ROOT_JSON <<'TRUSTJSON_EOF' || true
{"trust_version":1,"bootstrap_public":"f888995b798ff572ca7de08348f8a9a3d89e06c832a881fc01ad90aab11e0d8a","tuf":{"signatures":[{"keyid":"beb11c2abbf4df46523cc442fe012ed850c14045d7ebbfea917ae3ebe7d31b86","sig":"ce73f7cf5297bd0b52670ac181e375c3e0015d7bfe37d6428e8f6efe661f97b629fc5cbcaa05822c89d1beb71da90fc087a798fb0a00e10ecdcf7b642d3fce06"}],"signed":{"_type":"root","consistent_snapshot":true,"expires":"2027-12-22T20:43:30Z","keys":{"14ed4a4ab5edb3a0fc0a8e8f0c635294403cfd7235ce0d8819a05e2214a74ba3":{"keytype":"ed25519","keyval":{"public":"4dc77898863df9a6a3a1062c28b0a8074a04b569c045c18ffbdc73b799a14c69"},"scheme":"ed25519"},"1f336105db1c91e3d970cbdcb2923b0d964dbbe3d9d234c980c2b0b266070fa7":{"keytype":"ed25519","keyval":{"public":"c92270a45b82c64c0a4799203f4c4bf03bf624ca0fd008a52ad9301265a10f3a"},"scheme":"ed25519"},"3106c7c4958ce7ad12a5594cad0154eeb39b5b4e845a33ad944d0f6110c43e1e":{"keytype":"ed25519","keyval":{"public":"ddd6e367f12bbff814350f22a9a6297c7e4da53b83b36df0e0203fe5df0823aa"},"scheme":"ed25519"},"beb11c2abbf4df46523cc442fe012ed850c14045d7ebbfea917ae3ebe7d31b86":{"keytype":"ed25519","keyval":{"public":"f888995b798ff572ca7de08348f8a9a3d89e06c832a881fc01ad90aab11e0d8a"},"scheme":"ed25519"}},"roles":{"root":{"keyids":["beb11c2abbf4df46523cc442fe012ed850c14045d7ebbfea917ae3ebe7d31b86"],"threshold":1},"snapshot":{"keyids":["1f336105db1c91e3d970cbdcb2923b0d964dbbe3d9d234c980c2b0b266070fa7"],"threshold":1},"targets":{"keyids":["14ed4a4ab5edb3a0fc0a8e8f0c635294403cfd7235ce0d8819a05e2214a74ba3"],"threshold":1},"timestamp":{"keyids":["3106c7c4958ce7ad12a5594cad0154eeb39b5b4e845a33ad944d0f6110c43e1e"],"threshold":1}},"spec_version":"1.0.31","version":1}},"publishers":{"araea":{"role":"package","public":"7037db4b3bee8abdafc9f0da4e776463640d78ed18635c223727ddfe06f88131","note":"知微官方插件签名密钥"}},"signature":"2d00443f6bb2cafdb37b8f324c4d1f804bd489edd159b1df46a6b7e9ba1590ba31e0c0d2de59ab02b7d439cae8e7228ad855145d6de0cb8f47512e6e84592b00"}
TRUSTJSON_EOF

    # ================= 参数与环境默认值 =================
    HOME_DIR="${HOME:-/data/data/com.termux/files/home}"
    PREFIX_DIR="${PREFIX:-/data/data/com.termux/files/usr}"
    VERSION="$DEFAULT_VERSION"
    VERSION_EXPLICIT=0
    ROOT=""
    SERVICE=""
    SVDIR_OVERRIDE="${ACUMEN_SVDIR:-${ACUMEN_INSTALL_SVDIR:-${SVDIR:-}}}"
    OFFLINE_DIR="${ACUMEN_OFFLINE_DIR:-}"
    OFFLINE_TAR="${ACUMEN_OFFLINE_TAR:-}"
    TUF_REPOS=()
    MIRRORS=()
    SKIP_DEPS="${ACUMEN_SKIP_DEPS:-0}"
    YES_MODE="${ACUMEN_YES:-0}"
    NONINTERACTIVE="${ACUMEN_NONINTERACTIVE:-0}"
    SKIP_ROOT="${ACUMEN_SKIP_ROOT:-0}"
    NO_SERVICE=0
    NO_START=0
    NO_BOTS="${ACUMEN_SKIP_BOTS:-0}"
    DRY_RUN="${ACUMEN_DRY_RUN:-0}"
    SKIP_CONSOLE=0
    MIGRATE_V1=0
    V1_OLD_ROOT=""
    V1_STAGE=""
    V1_PRESERVE=""
    V1_ACTIVE=0
    MIGRATED_V1=0
    QQ_URL="${ACUMEN_QQ_SATORI_URL:-http://127.0.0.1:3001}"
    WX_URL="${ACUMEN_WX_SATORI_URL:-http://127.0.0.1:5601}"
    CONSOLE_PORT="${ACUMEN_CONSOLE_PORT:-0}"
    READY_TIMEOUT="${ACUMEN_READY_TIMEOUT:-60}"
    TRUST_FILE_OVERRIDE="${ACUMEN_TRUST_ROOT_FILE:-}"
    TUF_REPO_EXPLICIT="${ACUMEN_TUF_REPO:-}"
    SANDBOX_BASE="${ACUMEN_SANDBOX_BASE:-}"
    SANDBOX_MODE=0
    if [ "${ACUMEN_SANDBOX:-0}" = "1" ] || [ -n "$SANDBOX_BASE" ]; then SANDBOX_MODE=1; fi

    # 系统目录覆盖（测试沙箱用，正常运行不用设置）
    SHORTCUTS_DIR_OVERRIDE="${ACUMEN_SHORTCUTS_DIR:-}"
    SERVICE_D_DIR_OVERRIDE="${ACUMEN_SERVICE_D_DIR:-}"
    BOOT_DIR_OVERRIDE="${ACUMEN_BOOT_DIR:-}"
    BIN_LINK_DIR_OVERRIDE="${ACUMEN_BIN_LINK_DIR:-}"
    TERMUX_PROPERTIES_OVERRIDE="${ACUMEN_TERMUX_PROPERTIES:-}"
    LOCK_FILE_OVERRIDE="${ACUMEN_LOCK_FILE:-}"
    BASHRC_OVERRIDE="${ACUMEN_BASHRC:-}"

    usage() {
        cat <<'HELP_EOF'
知微（Acumen）一键安装 / 升级脚本（Android Termux）

用法：
  bash install.sh [选项]
  curl -fsSL <发布地址>/install.sh | bash -s -- [选项]

常用选项：
  --root <目录>            实例安装目录（默认 ~/acumen，环境变量 ACUMEN_HOME 可覆盖）
  --version <版本>         指定安装的版本（默认脚本内 DEFAULT_VERSION）
  --offline-dir <目录>     完全离线安装：离线包解压后的目录（或包含离线 tar.gz 的目录）
  --offline-tar <文件>     直接使用本地已下载的 offline.tar.gz 离线安装包
  --mirror <基础URL>       自定义下载镜像根（可多次传入，失败/低速自动换下一个源）
  --tuf-repo <URL>         插件在线更新源（默认 https://120.26.241.127/bot-updates/acumen-v3）
  --service <服务名>       runit 服务名（默认 acumen；已有 acumen3 实例可传 --service acumen3）
  --console-port <端口>    指定 Web 控制台端口（默认自动避开已占用端口）
  --satori-qq-url <URL>    QQ Satori 地址（默认 http://127.0.0.1:3001）
  --satori-wx-url <URL>    微信 Satori 地址（默认 http://127.0.0.1:5601）
  --no-bots                跳过 QQ/微信模块探测与账号写入
  --migrate-v1             从 1.x 旧版一次性升级：迁移配置/数据后清理旧版（不保留备份）
  --skip-deps              跳过 pkg 依赖安装（仍检查必需命令是否存在）
  --no-root                不配置 root 开机守护与系统电池白名单
  --no-service             不生成/管理 runit 服务（只装文件与插件）
  --no-start               安装后不启动服务（自检改为离线 doctor 与配置校验）
  --trust-root <文件>      自定义信任根 trust-root.json（bootstrap 公钥必须与官方一致）
  --ready-timeout <秒>     安装后启动自检超时（默认 60 秒）
  --yes / --non-interactive 非交互模式：不提问、不等待键盘，全自动完成
  --dry-run                只预检并打印安装计划，不下载、不写盘、不动服务
  -h, --help               显示本帮助
HELP_EOF
    }

    say() { printf '%s\n' "$*"; }
    ok() { printf '  [完成] %s\n' "$*"; }
    warn() { printf '  [提醒] %s\n' "$*" >&2; }
    step() { printf '\n== %s ==\n' "$*"; }
    fail() { printf '\n[安装中止] %s\n' "$*" >&2; exit 1; }

    # 安全的 shell 引用（输出可直接放进 sh/bash 脚本）
    shq() { python3 -c 'import shlex,sys; sys.stdout.write(shlex.quote(sys.argv[1]))' "$1"; }

    # 所有递归删除只能出现在此函数内，且必须经过严格非空与路径白名单校验
    safe_rmdir() {
        local target="${1:-}" rel rest
        case "$target" in
            ""|"/"|"."|".."|"./"|"//"|"$HOME_DIR"|"$PREFIX_DIR") return 1 ;;
        esac
        case "$target" in /*) ;; *) return 1 ;; esac
        case "/$target/" in */../*|*/./*) return 1 ;; esac
        [ -n "${tmp:-}" ] && [ -n "${ROOT:-}" ] || return 1
        [ "$target" != "$ROOT" ] || return 1
        case "$target" in
            "$tmp"|"$tmp"/*|"$ROOT"/.install.*|"$ROOT"/resources/.console-restore.*|"$ROOT"/packages/*/*) ;;
            *) return 1 ;;
        esac
        case "$target" in
            "$ROOT"/packages/*/*)
                rel="${target#"$ROOT"/packages/}"
                case "$rel" in
                    */*) rest="${rel#*/}"; case "$rest" in */*|"") return 1 ;; esac ;;
                    *) return 1 ;;
                esac
                case "$rel" in *[!A-Za-z0-9._/-]*) return 1 ;; esac
                case "$rel" in .*|*/.*|*..*) return 1 ;; esac
                ;;
        esac
        [ -e "$target" ] || [ -L "$target" ] || return 0
        rm -rf -- "$target"
    }

    # 一次性迁移清理：只允许删除实例内迁移产物、旧实例目录或备份目录，不做无校验的递归删除。
    purge_tree() {
        local target="${1:-}" base="${SANDBOX_BASE:-}"
        case "$target" in ""|"/"|"."|".."|"$HOME_DIR"|"$PREFIX_DIR"|*$'\n'*|*$'\r'*|*" "* ) return 1 ;; esac
        case "$target" in /*) ;; *) return 1 ;; esac
        if [ -n "$base" ]; then
            case "$target" in "$base"/*) ;; *) return 1 ;; esac
        else
            case "$target" in "$HOME_DIR"/*|"$PREFIX_DIR"/*|/data/local/tmp/*) ;; *) return 1 ;; esac
        fi
        python3 - "$target" <<'PY'
import os, shutil, sys
path = sys.argv[1]
if os.path.islink(path) or os.path.isfile(path):
    os.unlink(path)
elif os.path.isdir(path):
    shutil.rmtree(path)
PY
    }

    # ================= 解析命令行参数 =================
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --root) [ "$#" -ge 2 ] || fail "--root 需要一个目录参数"; ROOT="$2"; shift 2 ;;
            --version) [ "$#" -ge 2 ] || fail "--version 需要一个版本号"; VERSION="${2#v}"; VERSION_EXPLICIT=1; shift 2 ;;
            --offline-dir) [ "$#" -ge 2 ] || fail "--offline-dir 需要一个目录"; OFFLINE_DIR="$2"; shift 2 ;;
            --offline-tar) [ "$#" -ge 2 ] || fail "--offline-tar 需要一个文件路径"; OFFLINE_TAR="$2"; shift 2 ;;
            --mirror) [ "$#" -ge 2 ] || fail "--mirror 需要一个 URL"; MIRRORS+=("$2"); shift 2 ;;
            --tuf-repo) [ "$#" -ge 2 ] || fail "--tuf-repo 需要一个 URL"; TUF_REPOS+=("$2"); shift 2 ;;
            --service) [ "$#" -ge 2 ] || fail "--service 需要一个服务名"; SERVICE="$2"; shift 2 ;;
            --console-port) [ "$#" -ge 2 ] || fail "--console-port 需要一个端口号"; CONSOLE_PORT="$2"; shift 2 ;;
            --satori-qq-url) [ "$#" -ge 2 ] || fail "--satori-qq-url 需要一个 URL"; QQ_URL="$2"; shift 2 ;;
            --satori-wx-url) [ "$#" -ge 2 ] || fail "--satori-wx-url 需要一个 URL"; WX_URL="$2"; shift 2 ;;
            --trust-root) [ "$#" -ge 2 ] || fail "--trust-root 需要一个文件路径"; TRUST_FILE_OVERRIDE="$2"; shift 2 ;;
            --ready-timeout) [ "$#" -ge 2 ] || fail "--ready-timeout 需要秒数"; READY_TIMEOUT="$2"; shift 2 ;;
            --skip-deps) SKIP_DEPS=1; shift ;;
            --yes|-y|--non-interactive) YES_MODE=1; NONINTERACTIVE=1; shift ;;
            --no-root|--skip-root) SKIP_ROOT=1; shift ;;
            --no-service) NO_SERVICE=1; shift ;;
            --no-start) NO_START=1; shift ;;
            --no-bots) NO_BOTS=1; shift ;;
            --migrate-v1|--from-v1) MIGRATE_V1=1; YES_MODE=1; NONINTERACTIVE=1; shift ;;
            --skip-console) SKIP_CONSOLE=1; shift ;;
            --dry-run) DRY_RUN=1; shift ;;
            -h|--help) usage; exit 0 ;;
            *) fail "不认识参数「$1」。运行 bash install.sh --help 查看帮助。" ;;
        esac
    done

    if [ -n "${ACUMEN_MIRRORS:-}" ]; then
        for m in $ACUMEN_MIRRORS; do [ -n "$m" ] && MIRRORS+=("$m"); done
    fi
    if [ -n "$TUF_REPO_EXPLICIT" ] && [ "${#TUF_REPOS[@]}" -eq 0 ]; then
        for r in $TUF_REPO_EXPLICIT; do TUF_REPOS+=("$r"); done
    fi
    [ "${#TUF_REPOS[@]}" -gt 0 ] || TUF_REPOS=("$DEFAULT_TUF_REPO")
    for r in "${TUF_REPOS[@]}"; do
        case "$r" in https://*|http://127.0.0.1:*|http://localhost:*) ;; *) fail "更新源地址必须走 https（本机测试可用 127.0.0.1 http）：$r" ;; esac
    done

    # 优先级：--root CLI > ACUMEN_INSTALL_ROOT > ACUMEN_HOME > ~/acumen（不读 ACUMEN2_HOME，避免被旧环境变量带去生产目录）
    [ -n "$ROOT" ] || ROOT="${ACUMEN_INSTALL_ROOT:-${ACUMEN_HOME:-$HOME_DIR/acumen}}"
    [ -n "$SERVICE" ] || SERVICE="${ACUMEN_INSTALL_SERVICE:-${ACUMEN_SERVICE:-acumen}}"
    [ -n "$SVDIR_OVERRIDE" ] || SVDIR_OVERRIDE="$PREFIX_DIR/var/service"
    SVDIR_DIR="$SVDIR_OVERRIDE"
    SVC="$SVDIR_DIR/$SERVICE"
    SHORTCUTS_DIR="${SHORTCUTS_DIR_OVERRIDE:-$HOME_DIR/.shortcuts}"
    SERVICE_D_DIR="${SERVICE_D_DIR_OVERRIDE:-/data/adb/service.d}"
    BOOT_DIR="${BOOT_DIR_OVERRIDE:-$HOME_DIR/.termux/boot}"
    BIN_LINK_DIR="${BIN_LINK_DIR_OVERRIDE:-$PREFIX_DIR/bin}"
    TERMUX_PROPERTIES="${TERMUX_PROPERTIES_OVERRIDE:-$HOME_DIR/.termux/termux.properties}"
    if [ -n "$SANDBOX_BASE" ]; then
        if [ -z "${ACUMEN_SVDIR:-}" ] && [ -z "${ACUMEN_INSTALL_SVDIR:-}" ]; then
            SVDIR_DIR="$SANDBOX_BASE/service"; SVC="$SVDIR_DIR/$SERVICE"
        fi
        [ -n "$SHORTCUTS_DIR_OVERRIDE" ] || SHORTCUTS_DIR="$SANDBOX_BASE/shortcuts"
        [ -n "$SERVICE_D_DIR_OVERRIDE" ] || SERVICE_D_DIR="$SANDBOX_BASE/service.d"
        [ -n "$BOOT_DIR_OVERRIDE" ] || BOOT_DIR="$SANDBOX_BASE/boot"
        [ -n "$BIN_LINK_DIR_OVERRIDE" ] || BIN_LINK_DIR="$SANDBOX_BASE/bin-link"
        [ -n "$TERMUX_PROPERTIES_OVERRIDE" ] || TERMUX_PROPERTIES="$SANDBOX_BASE/termux.properties"
        [ -n "$BASHRC_OVERRIDE" ] || BASHRC_OVERRIDE="$SANDBOX_BASE/bashrc"
    fi
    BASHRC_FILE="${BASHRC_OVERRIDE:-$HOME_DIR/.bashrc}"

    [[ "$SERVICE" =~ ^[A-Za-z0-9][A-Za-z0-9_.-]*$ ]] || fail "服务名不合法：$SERVICE（只能用字母数字点横线，且以字母数字开头）"
    [[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+([.-][A-Za-z0-9.]+)?$ ]] || fail "版本号格式不对：$VERSION"
    case "$ROOT" in
        ""|"/"|"$HOME_DIR"|"$PREFIX_DIR"|*" "*|*$'\n'*|*$'\r'*) fail "实例目录不合适：「$ROOT」（不要指向系统根、家目录本身，路径不要含空格或换行）" ;;
    esac
    case "$SVDIR_DIR" in ""|"/"|"$HOME_DIR") fail "runit 服务父目录不合适：$SVDIR_DIR" ;; esac
    [[ "$READY_TIMEOUT" =~ ^[0-9]+$ ]] || fail "--ready-timeout 要是整数秒"
    [[ "$CONSOLE_PORT" =~ ^[0-9]+$ ]] || fail "--console-port 要是整数端口号"
    if [ "$CONSOLE_PORT" != "0" ] && { [ "$CONSOLE_PORT" -lt 1024 ] || [ "$CONSOLE_PORT" -gt 65535 ]; }; then
        fail "控制台端口要在 1024 到 65535 之间"
    fi

    # 沙箱硬保护：一旦指定 ACUMEN_SANDBOX_BASE，所有会写入的目录都必须在它里面
    in_sandbox_base() {
        local p="${1:-}" base="${SANDBOX_BASE:-}"
        [ -n "$base" ] || return 1
        case "$p" in "$base"|"$base"/*) return 0 ;; *) return 1 ;; esac
    }
    if [ -n "$SANDBOX_BASE" ]; then
        for p in "$ROOT" "$SVDIR_DIR" "$SHORTCUTS_DIR" "$SERVICE_D_DIR" "$BOOT_DIR" "$BIN_LINK_DIR" "$TERMUX_PROPERTIES"; do
            in_sandbox_base "$p" || fail "沙箱保护：路径 $p 不在测试沙箱 $SANDBOX_BASE 内，已拒绝执行"
        done
    fi
    if [ "$SANDBOX_MODE" = "1" ]; then
        case "$ROOT" in "$HOME_DIR/dev/acumen3"|"$HOME_DIR/dev/acumen"|"$HOME_DIR/acumen3") fail "沙箱模式拒绝触碰生产实例目录 $ROOT" ;; esac
    fi

    # ================= 预检 =================
    if [ "${EUID:-$(id -u)}" -eq 0 ] && [ "${ACUMEN_ALLOW_ROOT_USER:-0}" != "1" ]; then
        fail "请直接打开 Termux 在普通用户下运行本脚本，不要在 su root 终端里安装（root 守护会自动调用 su）。"
    fi
    ARCH="$(uname -m 2>/dev/null || echo unknown)"
    if [ "$ARCH" != "aarch64" ] && [ "$ARCH" != "arm64" ]; then
        fail "当前设备 CPU 架构是 $ARCH；知微 Termux 版目前只支持 arm64（aarch64）手机。"
    fi
    IS_TERMUX=0
    case "$PREFIX_DIR" in *com.termux*) IS_TERMUX=1 ;; esac
    [ -n "${TERMUX_VERSION:-}" ] && IS_TERMUX=1
    [ -x /system/bin/getprop ] && IS_TERMUX=1
    if [ "$IS_TERMUX" != "1" ] && [ "$SANDBOX_MODE" != "1" ]; then
        fail "没有检测到 Android Termux 环境。请在 Termux 应用里直接运行本脚本。"
    fi

    # ================= 旧版 1.x 一次性升级检测（迁移完成后此段会被清理） =================
    v1_is_instance() {
        local dir="$1"
        [ -d "$dir" ] && [ -f "$dir/config.toml" ] && [ -x "$dir/acumen" ] && [ ! -f "$dir/bin/acumen" ] && [ ! -f "$dir/state/packages.json" ] && { [ -f "$dir/data/bot.db" ] || [ -d "$dir/data" ]; }
    }
    find_v1_root() {
        local cand recorded=""
        if [ -f "$PREFIX_DIR/var/lib/acumen/home" ]; then
            recorded=$(head -n 1 "$PREFIX_DIR/var/lib/acumen/home" 2>/dev/null || true)
        fi
        for cand in "${ACUMEN_V1_HOME:-}" "$ROOT" "$recorded" "$HOME_DIR/acumen"; do
            [ -n "$cand" ] || continue
            if v1_is_instance "$cand"; then
                (cd -- "$cand" 2>/dev/null && pwd -P)
                return 0
            fi
        done
        return 1
    }
    restore_v1_on_failure() {
        [ "${V1_ACTIVE:-0}" = "1" ] || return 0
        local _sv="$(command -v sv 2>/dev/null || echo "$PREFIX_DIR/bin/sv")"
        if [ -n "${SVC:-}" ] && [ -d "$SVC" ]; then
            touch "$SVC/down" 2>/dev/null || true
            if [ -x "$_sv" ] && [ -e "$SVC/supervise/ok" ]; then
                SVDIR="${SVDIR_DIR:-}" "$_sv" -w 6 down "$SVC" </dev/null 9>&- >/dev/null 2>&1 || true
            fi
        fi
        python3 - "${ROOT:-}" <<'PY'
import os, signal, sys, time
root = os.path.realpath(sys.argv[1]).rstrip('/') if sys.argv[1] else ''
if root:
    def targets():
        out = []
        for name in os.listdir('/proc'):
            if not name.isdigit():
                continue
            try:
                exe = os.readlink(f'/proc/{name}/exe').replace(' (deleted)', '')
            except Exception:
                continue
            if exe == root or exe.startswith(root + '/'):
                out.append(int(name))
        return out
    for pid in targets():
        try: os.kill(pid, signal.SIGTERM)
        except Exception: pass
    deadline = time.time() + 5
    while time.time() < deadline and targets():
        time.sleep(0.2)
    for pid in targets():
        try: os.kill(pid, signal.SIGKILL)
        except Exception: pass
PY
        if [ -n "${ROOT:-}" ] && [ -e "$ROOT" ]; then purge_tree "$ROOT" || true; fi
        if [ -n "${V1_STAGE:-}" ] && [ -d "$V1_STAGE" ]; then
            if [ -n "${V1_OLD_ROOT:-}" ] && [ -e "$V1_OLD_ROOT" ]; then purge_tree "$V1_OLD_ROOT" || true; fi
            mv -- "$V1_STAGE" "$V1_OLD_ROOT" 2>/dev/null || true
        fi
        if [ -n "${V1_PRESERVE:-}" ] && [ -d "$V1_PRESERVE" ]; then
            if [ -f "$V1_PRESERVE/bin-acumen" ]; then
                mkdir -p -- "$BIN_LINK_DIR" 2>/dev/null || true
                mv -f -- "$V1_PRESERVE/bin-acumen" "$BIN_LINK_DIR/acumen" 2>/dev/null || true
            fi
            if [ -f "$V1_PRESERVE/var-home" ]; then
                mkdir -p -- "$PREFIX_DIR/var/lib/acumen" 2>/dev/null || true
                mv -f -- "$V1_PRESERVE/var-home" "$PREFIX_DIR/var/lib/acumen/home" 2>/dev/null || true
            fi
            if [ -d "$V1_PRESERVE/svc-main" ] && [ -n "${SVC:-}" ]; then
                mkdir -p -- "$SVDIR_DIR" 2>/dev/null || true
                mv -- "$V1_PRESERVE/svc-main" "$SVC" 2>/dev/null || true
            fi
            if [ -d "$V1_PRESERVE/svc-acumen" ] && [ "$SVDIR_DIR/acumen" != "${SVC:-}" ]; then
                mkdir -p -- "$SVDIR_DIR" 2>/dev/null || true
                mv -- "$V1_PRESERVE/svc-acumen" "$SVDIR_DIR/acumen" 2>/dev/null || true
            fi
            if [ -d "$V1_PRESERVE/svc-panel" ]; then
                mkdir -p -- "$SVDIR_DIR" 2>/dev/null || true
                mv -- "$V1_PRESERVE/svc-panel" "$SVDIR_DIR/acumen-panel" 2>/dev/null || true
            fi
            if [ "$SANDBOX_MODE" != "1" ] && [ -s "$V1_PRESERVE/keeper.sh" ] && command -v su >/dev/null 2>&1; then
                timeout 15 su -c "cat > '/data/adb/service.d/$SERVICE.sh' && chmod 0755 '/data/adb/service.d/$SERVICE.sh' && sh '/data/adb/service.d/$SERVICE.sh' start" < "$V1_PRESERVE/keeper.sh" 9>&- >/dev/null 2>&1 || true
            fi
            purge_tree "$V1_PRESERVE" 2>/dev/null || true
        fi
        if [ -x "$_sv" ]; then
            for _s in "$SVDIR_DIR/acumen" "$SVDIR_DIR/acumen-panel" "${SVC:-}"; do
                [ -n "$_s" ] && [ -d "$_s" ] || continue
                if [ ! -e "$_s/down" ]; then
                    SVDIR="$SVDIR_DIR" "$_sv" -w 5 up "$_s" </dev/null 9>&- >/dev/null 2>&1 || true
                fi
            done
        fi
    }
    if [ "$MIGRATE_V1" = "1" ]; then
        V1_OLD_ROOT="$(find_v1_root || true)"
        [ -n "$V1_OLD_ROOT" ] || fail "没有找到 1.x 旧版知微实例（需要旧目录里有 config.toml、acumen 可执行文件与 data/）。"
        case "$V1_OLD_ROOT" in ""|"/"|"$HOME_DIR"|"$PREFIX_DIR"|*$'\n'*|*$'\r'*|*" "*) fail "旧版实例目录不合适：$V1_OLD_ROOT" ;; esac
        if [ -n "$SANDBOX_BASE" ]; then
            case "$V1_OLD_ROOT" in "$SANDBOX_BASE"/*) ;; *) fail "沙箱保护：旧版目录 $V1_OLD_ROOT 不在沙箱 $SANDBOX_BASE 内，已拒绝执行" ;; esac
        fi
        V1_STAGE="$(dirname -- "$V1_OLD_ROOT")/.acumen-v1-stage-$$"
        V1_PRESERVE="${SANDBOX_BASE:-$HOME_DIR}/.acumen-v1-preserve-$$"
        if [ -n "$SANDBOX_BASE" ]; then
            case "$V1_STAGE" in "$SANDBOX_BASE"/*) ;; *) fail "沙箱保护：旧版暂存目录不在沙箱内" ;; esac
            case "$V1_PRESERVE" in "$SANDBOX_BASE"/*) ;; *) fail "沙箱保护：旧版保留目录不在沙箱内" ;; esac
        fi
        [ ! -e "$V1_STAGE" ] || fail "旧版暂存目录已存在：$V1_STAGE"
        [ ! -e "$V1_PRESERVE" ] || fail "旧版保留目录已存在：$V1_PRESERVE"
    fi

    # dry-run：纯只读预检，不创建任何目录、不获取锁、不下载
    if [ "$DRY_RUN" = "1" ]; then
        say "【演练模式】以下只是安装计划，不会下载文件、写目录或改动服务。"
        say "  实例目录：$ROOT"
        say "  目标版本：$VERSION"
        say "  runit 服务：$SERVICE（目录 $SVC）"
        say "  插件更新源：${TUF_REPOS[*]}"
        if [ -n "$OFFLINE_DIR" ]; then
            say "  安装方式：本地离线目录 $OFFLINE_DIR"
        elif [ -n "$OFFLINE_TAR" ]; then
            say "  安装方式：本地离线压缩包 $OFFLINE_TAR"
        else
            say "  安装方式：在线下载 ${ACUMEN_RELEASE_DIR:-$GITHUB_RELEASE_BASE/v$VERSION} 与镜像回退源"
        fi
        say "  快捷方式目录：$SHORTCUTS_DIR"
        say "  跳过依赖安装：$SKIP_DEPS；非交互：$([ "$YES_MODE" = 1 ] || [ "$NONINTERACTIVE" = 1 ] && echo 是 || echo 否)"
        if [ "$MIGRATE_V1" = "1" ] && [ -n "$V1_OLD_ROOT" ]; then
            say "  检测到 1.x 旧版实例：$V1_OLD_ROOT"
            say "  本次为一次性升级迁移：迁移配置、插件数据与聊天记录到 $ROOT，核验通过后清理旧版（不保留旧版备份）。"
        elif [ -x "$ROOT/bin/acumen" ]; then
            say "  检测到已有实例：$("$ROOT/bin/acumen" version 2>/dev/null </dev/null || echo 版本未知)，本次将是平滑升级并备份。"
        else
            say "  本次为全新安装。"
        fi
        python3 - "$ROOT" <<'PY' || true
import os, sys
probe = sys.argv[1]
while not os.path.exists(probe) and probe not in ("/", ""):
    probe = os.path.dirname(probe)
try:
    st = os.statvfs(probe)
    free_mb = st.f_bavail * st.f_frsize // (1024 * 1024)
    print(f"  目标磁盘可用空间：约 {free_mb} MB")
except Exception as e:
    print(f"  无法读取磁盘空间：{e}")
PY
        say "【演练结束】确认无误后去掉 --dry-run 即可正式安装。"
        exit 0
    fi

    # 非 dry-run 才建目录与拿锁
    if [ "$MIGRATE_V1" = "1" ]; then
        step "0/7 正在停止旧版 1.x 并准备一次性升级…"
        mkdir -p -- "$V1_PRESERVE" 2>/dev/null || fail "无法创建旧版临时保留目录 $V1_PRESERVE"
        chmod 700 "$V1_PRESERVE" 2>/dev/null || true
        trap 'rc=$?; if [ "${install_ok:-0}" != "1" ] && [ "${V1_ACTIVE:-0}" = "1" ]; then restore_v1_on_failure || true; fi; exit $rc' EXIT INT TERM HUP
        _v1_sv="$(command -v sv 2>/dev/null || echo "$PREFIX_DIR/bin/sv")"
        for _old_svc in "$SVC" "$SVDIR_DIR/acumen" "$SVDIR_DIR/acumen-panel"; do
            [ -d "$_old_svc" ] || continue
            if [ -x "$_v1_sv" ] && [ -e "$_old_svc/supervise/ok" ]; then
                SVDIR="$SVDIR_DIR" "$_v1_sv" -w 8 down "$_old_svc" </dev/null 9>&- >/dev/null 2>&1 || true
            fi
        done
        python3 - "$V1_OLD_ROOT" <<'PY'
import os, signal, sys, time
old = os.path.realpath(sys.argv[1]).rstrip('/')
def targets():
    out = []
    for name in os.listdir('/proc'):
        if not name.isdigit():
            continue
        try:
            exe = os.readlink(f'/proc/{name}/exe').replace(' (deleted)', '')
        except Exception:
            continue
        if exe == old or exe.startswith(old + '/'):
            out.append(int(name))
    return out
for pid in targets():
    try: os.kill(pid, signal.SIGTERM)
    except Exception: pass
deadline = time.time() + 6
while time.time() < deadline and targets():
    time.sleep(0.2)
for pid in targets():
    try: os.kill(pid, signal.SIGKILL)
    except Exception: pass
PY
        if [ "$SANDBOX_MODE" != "1" ] && command -v su >/dev/null 2>&1; then
            timeout 10 su -c "cat '/data/adb/service.d/$SERVICE.sh' 2>/dev/null || cat /data/adb/service.d/acumen.sh 2>/dev/null" </dev/null 9>&- > "$V1_PRESERVE/keeper.sh" 2>/dev/null || true
            timeout 10 su -c "for f in '/data/adb/service.d/$SERVICE.sh' /data/adb/service.d/acumen.sh; do [ -f \"\$f\" ] && sh \"\$f\" stop >/dev/null 2>&1 || true; done" </dev/null 9>&- >/dev/null 2>&1 || true
        fi
        for _pair in "$SVC|svc-main" "$SVDIR_DIR/acumen|svc-acumen" "$SVDIR_DIR/acumen-panel|svc-panel"; do
            _src="${_pair%%|*}"; _tag="${_pair##*|}"
            [ -d "$_src" ] || continue
            [ -e "$V1_PRESERVE/$_tag" ] && continue
            mv -- "$_src" "$V1_PRESERVE/$_tag" 2>/dev/null || true
        done
        if [ -f "$BIN_LINK_DIR/acumen" ] && ! grep -q '^# acumen-managed-shim' "$BIN_LINK_DIR/acumen" 2>/dev/null; then
            mv -f -- "$BIN_LINK_DIR/acumen" "$V1_PRESERVE/bin-acumen" 2>/dev/null || true
        fi
        if [ -f "$PREFIX_DIR/var/lib/acumen/home" ]; then
            mv -f -- "$PREFIX_DIR/var/lib/acumen/home" "$V1_PRESERVE/var-home" 2>/dev/null || true
        fi
        mv -- "$V1_OLD_ROOT" "$V1_STAGE" || fail "无法移动旧版目录 $V1_OLD_ROOT"
        V1_ACTIVE=1
        ok "已停止并暂存旧版 1.x（正式迁移完成后旧版目录与残留会全部清理，不保留备份）"
    fi
    mkdir -p -- "$ROOT" || fail "无法创建实例目录 $ROOT（请检查存储权限或空间）"
    ROOT="$(cd -- "$ROOT" 2>/dev/null && pwd -P)" || fail "无法进入实例目录 $ROOT"
    if [ -n "$SANDBOX_BASE" ]; then
        case "$ROOT" in "$SANDBOX_BASE"/*) ;; *) fail "解析后的实例目录不在沙箱内" ;; esac
    fi
    SVC="$SVDIR_DIR/$SERVICE"

    if [ -n "$LOCK_FILE_OVERRIDE" ]; then
        LOCK_FILE="$LOCK_FILE_OVERRIDE"
    elif [ -n "$SANDBOX_BASE" ]; then
        LOCK_FILE="$SANDBOX_BASE/install.lock"
    else
        LOCK_FILE="${TMPDIR:-$PREFIX_DIR/tmp}/acumen-install-${SERVICE}.lock"
    fi
    mkdir -p -- "$(dirname -- "$LOCK_FILE")" 2>/dev/null || true
    exec 9>"$LOCK_FILE" || fail "无法打开安装锁文件（可用 ACUMEN_LOCK_FILE 指定别的位置）。"
    if command -v flock >/dev/null 2>&1; then
        flock -n 9 || fail "另一个知微安装正在运行（锁被占用）。请等它完成后再试，不要同时开两个安装窗口。"
    fi

    PRE_EXISTING=0
    if [ -f "$ROOT/config.toml" ] || [ -f "$ROOT/bin/acumen" ]; then PRE_EXISTING=1; fi

    # ================= 回滚与清理状态 =================
    tmp="$(mktemp -d "$ROOT/.install.XXXXXXXX")" || fail "无法创建安装临时目录"
    mutated=0
    install_ok=0
    backup_dir=""
    prev_down=0
    prev_running=0
    [ -e "$SVC/down" ] && prev_down=1

    # ================= 通用运行辅助 =================
    host_cli() {
        "$ROOT/bin/acumen" "$@" </dev/null 9>&-
    }

    host_pid_alive() {
        python3 - "$ROOT" <<'PY'
import os, sys
root = sys.argv[1]
try:
    pid = int(open(os.path.join(root, "run", "host.pid")).read().strip())
except Exception:
    raise SystemExit(1)
if pid <= 1 or not os.path.isdir(f"/proc/{pid}"):
    raise SystemExit(1)
try:
    cmd = open(f"/proc/{pid}/cmdline", "rb").read()
except Exception:
    raise SystemExit(1)
raise SystemExit(0 if root.encode() in cmd else 1)
PY
    }

    host_ready() {
        python3 - "$ROOT" <<'PY'
import json, os, sys, urllib.parse, urllib.request
root = sys.argv[1]
try:
    pid = int(open(os.path.join(root, "run", "host.pid")).read().strip())
    if pid <= 1 or not os.path.isdir(f"/proc/{pid}"):
        raise SystemExit(1)
    raw = open(os.path.join(root, "state", "console-url.txt"), encoding="utf-8").read().strip().splitlines()[0].strip()
    u = urllib.parse.urlsplit(raw)
    if u.scheme != "http" or (u.hostname or "") not in ("127.0.0.1", "localhost", "::1"):
        raise SystemExit(1)
    token = urllib.parse.parse_qs(u.query).get("t", [""])[0]
    req = urllib.request.Request(f"http://{u.netloc}/api/state", headers={"Cookie": "acumen_token=" + token})
    with urllib.request.urlopen(req, timeout=2) as r:
        d = json.loads(r.read().decode("utf-8"))
    hpid = int((d.get("host") or {}).get("pid") or 0)
    raise SystemExit(0 if hpid == pid and hpid > 1 else 1)
except Exception:
    raise SystemExit(1)
PY
    }

    runsvdir_alive_for_svd() {
        python3 - "$SVDIR_DIR" "$PREFIX_DIR" <<'PY'
import os, sys
svd, prefix = sys.argv[1], sys.argv[2]
me = os.getpid()
for name in os.listdir("/proc"):
    if not name.isdigit() or int(name) == me:
        continue
    try:
        raw = open(f"/proc/{name}/cmdline", "rb").read()
        args = [x.decode("utf-8", "replace") for x in raw.split(b"\0") if x]
    except Exception:
        continue
    if args and os.path.basename(args[0]) == "runsvdir" and svd in args[1:]:
        raise SystemExit(0)
if svd == os.path.join(prefix, "var/service"):
    try:
        pid = int(open(os.path.join(prefix, "var/run/service-daemon.pid")).read().strip())
        args = open(f"/proc/{pid}/cmdline", "rb").read().split(b"\0")
        if args and os.path.basename(args[0].decode()) == "runsvdir":
            raise SystemExit(0)
    except SystemExit:
        raise
    except Exception:
        pass
raise SystemExit(1)
PY
    }

    SV_BIN="$(command -v sv 2>/dev/null || echo "$PREFIX_DIR/bin/sv")"
    sv_call() {
        local w="${SV_WAIT:-10}"
        SVDIR="$SVDIR_DIR" "$SV_BIN" -w "$w" "$@" </dev/null 9>&- >/dev/null 2>&1
    }

    ensure_supervision() {
        [ "$NO_SERVICE" = "1" ] && return 0
        mkdir -p -- "$SVDIR_DIR" "$ROOT/logs" "$ROOT/run" || return 1
        if [ "$SVDIR_DIR" != "$PREFIX_DIR/var/service" ] || [ "$SANDBOX_MODE" = "1" ]; then
            # 独立 SVDIR：只启动/复用专门盯这个目录的 runsvdir，绝不动系统全局 service-daemon
            if ! runsvdir_alive_for_svd; then
                local rs="$PREFIX_DIR/bin/runsvdir"
                [ -x "$rs" ] || rs="$(command -v runsvdir 2>/dev/null || true)"
                [ -n "$rs" ] || { warn "找不到 runsvdir（runit 组件缺失）。"; return 2; }
                ( exec 9>&-; cd "$SVDIR_DIR" && exec setsid "$rs" "$SVDIR_DIR" </dev/null >"$ROOT/logs/runsvdir.log" 2>&1 ) &
                echo $! > "$ROOT/run/runsvdir.pid"
            fi
        else
            if ! runsvdir_alive_for_svd; then
                if command -v service-daemon >/dev/null 2>&1; then
                    service-daemon start </dev/null 9>&- >/dev/null 2>&1 || true
                fi
            fi
        fi
        local i
        for ((i = 0; i < 100; i++)); do
            [ -e "$SVC/supervise/ok" ] && return 0
            if ! runsvdir_alive_for_svd && [ "$i" -gt 5 ]; then break; fi
            sleep 0.2
        done
        [ -e "$SVC/supervise/ok" ] && return 0
        warn "runit 监督树还没接管服务目录（首次安装 termux-services 有时需要重开 Termux）。"
        return 2
    }

    start_direct_fallback() {
        # runit 暂不可用时的兜底直接拉起（用 pidfile 精确管理，不按名字模糊杀进程）
        mkdir -p -- "$ROOT/logs" "$ROOT/run"
        ( exec 9>&-; setsid "$SVC/run" </dev/null >>"$ROOT/logs/direct-run.log" 2>&1 ) &
        echo $! > "$ROOT/run/direct.pid"
    }

    stop_service_graceful() {
        local timeout_s="${1:-20}" i
        if [ -d "$SVC" ]; then
            touch "$SVC/down" 2>/dev/null || true
            if [ -x "$SV_BIN" ] && [ -e "$SVC/supervise/ok" ]; then
                SV_WAIT="$timeout_s" sv_call down "$SVC" || sv_call down "$SVC" || true
            fi
        fi
        local hp=""
        hp=$(cat "$ROOT/run/host.pid" 2>/dev/null || true)
        case "$hp" in ''|*[!0-9]*) hp="" ;; esac
        if [ -n "$hp" ] && [ "$hp" -gt 1 ] && [ -d "/proc/$hp" ]; then
            if tr '\0' ' ' < "/proc/$hp/cmdline" 2>/dev/null | grep -F -- "$ROOT" >/dev/null 2>&1; then
                kill -TERM "$hp" 2>/dev/null || true
            fi
        fi
        for ((i = 0; i < timeout_s * 5; i++)); do
            host_pid_alive || return 0
            sleep 0.2
        done
        if [ -n "$hp" ] && [ "$hp" -gt 1 ] && [ -d "/proc/$hp" ]; then
            if tr '\0' ' ' < "/proc/$hp/cmdline" 2>/dev/null | grep -F -- "$ROOT" >/dev/null 2>&1; then
                kill -KILL "$hp" 2>/dev/null || true
            fi
        fi
        sleep 0.3
        return 0
    }

    # ================= 失败自动回滚 =================
    restore_file() {
        # restore_file <backup_file> <target_file> <mode>
        local src="$1" dst="$2" mode="$3" tmpdst
        tmpdst="${dst}.rb.$$"
        if [ -f "$src" ]; then
            cp -p -- "$src" "$tmpdst" && chmod "$mode" "$tmpdst" && mv -f -- "$tmpdst" "$dst"
        else
            rm -f -- "$dst"
        fi
    }

    do_rollback() {
        local okflag=0
        if [ -d "$SVC" ] && [ -x "$SV_BIN" ]; then
            touch "$SVC/down" 2>/dev/null || true
            sv_call down "$SVC" || true
            if [ "$PRE_EXISTING" != "1" ] && [ -d "$SVC/log/supervise" ]; then sv_call down "$SVC/log" || true; fi
        fi
        stop_service_graceful 15 || true

        restore_file "$backup_dir/acumen" "$ROOT/bin/acumen" 0755 || okflag=1
        restore_file "$backup_dir/config.toml" "$ROOT/config.toml" 0600 || okflag=1
        restore_file "$backup_dir/packages.json" "$ROOT/state/packages.json" 0600 || okflag=1
        restore_file "$backup_dir/trust-root.json" "$ROOT/trust/trust-root.json" 0644 || okflag=1

        if [ -f "$backup_dir/pkg-dirs.txt" ] && [ -d "$ROOT/packages" ]; then
            local newdir
            while IFS= read -r newdir; do
                [ -n "$newdir" ] || continue
                safe_rmdir "$newdir" || true
            done < <(python3 - "$ROOT/packages" "$backup_dir/pkg-dirs.txt" <<'PY'
import os, sys
pkg_root, list_file = sys.argv[1], sys.argv[2]
old = set()
try:
    old = set(x.strip() for x in open(list_file, encoding="utf-8") if x.strip())
except Exception:
    pass
def safe_name(s):
    return s and not s.startswith(".") and ".." not in s and all(c.isalnum() or c in "_.-" for c in s)
for pid in sorted(os.listdir(pkg_root)):
    if not safe_name(pid):
        continue
    pdir = os.path.join(pkg_root, pid)
    if not os.path.isdir(pdir) or os.path.islink(pdir):
        continue
    for ver in sorted(os.listdir(pdir)):
        if not safe_name(ver):
            continue
        rel = pid + "/" + ver
        full = os.path.join(pdir, ver)
        if rel not in old and os.path.isdir(full) and not os.path.islink(full):
            print(full)
PY
)
            find "$ROOT/packages" -mindepth 1 -maxdepth 1 -type d -empty -exec rmdir {} + 2>/dev/null || true
        fi

        if [ -d "$backup_dir/console-dir" ]; then
            if [ -d "$ROOT/resources/console" ]; then
                mv "$ROOT/resources/console" "$tmp/old-console-failed" 2>/dev/null || true
            fi
            cp -a -- "$backup_dir/console-dir" "$ROOT/resources/console" || okflag=1
        fi

        if [ "$NO_SERVICE" != "1" ] && [ -d "$SVC" ]; then
            if [ -f "$backup_dir/runit-run" ]; then restore_file "$backup_dir/runit-run" "$SVC/run" 0755 || true; fi
            if [ -f "$backup_dir/runit-finish" ]; then restore_file "$backup_dir/runit-finish" "$SVC/finish" 0755 || true; fi
            if [ -f "$backup_dir/runit-log-run" ]; then restore_file "$backup_dir/runit-log-run" "$SVC/log/run" 0755 || true; fi
        fi

        if [ "$PRE_EXISTING" = "1" ] && [ "$prev_down" = "0" ] && [ "$NO_SERVICE" != "1" ] && [ "$NO_START" != "1" ]; then
            rm -f -- "$SVC/down" 2>/dev/null || true
            ensure_supervision >/dev/null 2>&1 || true
            sv_call up "$SVC" || true
            local i
            for ((i = 0; i < 150; i++)); do
                if host_ready; then
                    say "已自动回滚到原来的可用版本，知微已恢复运行，数据与配置完好。"
                    say "  安装前的完整备份保留在：$backup_dir"
                    return "$okflag"
                fi
                sleep 0.2
            done
            warn "已恢复原来的文件，但等待服务重新就绪超时。请查看日志：$ROOT/logs/plugin-host.log"
            say "  原始可用文件备份在：$backup_dir"
            return 1
        fi

        if [ -d "$SVC" ]; then
            touch "$SVC/down" 2>/dev/null || true
            sv_call down "$SVC" || true
        fi
        if [ "$PRE_EXISTING" = "1" ]; then
            say "已自动回滚到安装前的文件。你原来的服务本来处于停止状态，已保持停止。"
        else
            say "全新安装未成功，已停止服务并保留诊断文件，系统其它部分不受影响。"
        fi
        say "  安装前备份与诊断位置：$backup_dir"
        say "  运行日志目录：$ROOT/logs"
        return "$okflag"
    }

    on_exit() {
        local rc=$?
        trap - EXIT
        trap - INT TERM HUP
        if [ "${install_ok:-0}" != "1" ] && [ "${V1_ACTIVE:-0}" = "1" ]; then
            printf '\n[恢复旧版] 一次性升级未完成，正在恢复旧版 1.x 目录与服务…\n' >&2
            restore_v1_on_failure || true
        elif [ "${install_ok:-0}" != "1" ] && [ "${mutated:-0}" = "1" ] && [ -n "${backup_dir:-}" ] && [ -d "$backup_dir" ]; then
            printf '\n[自动回滚] 安装未通过自检，正在恢复到安装前状态…\n' >&2
            do_rollback || true
        elif [ "${install_ok:-0}" != "1" ]; then
            printf '尚未替换正在运行的程序，现有知微（如有）不受影响。\n' >&2
        fi
        if [ -n "${tmp:-}" ] && [ -d "$tmp" ]; then
            safe_rmdir "$tmp" || true
        fi
        if [ "${install_ok:-0}" = "1" ]; then
            exit 0
        fi
        [ "$rc" -ne 0 ] || rc=1
        exit "$rc"
    }
    trap on_exit EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM
    trap 'exit 129' HUP

    # ================= 1/7 运行依赖 =================
    step "1/7 正在检查并安装运行组件（已有组件会自动跳过）…"
    declare -A PKG_SEEN=()
    pkg_list=()
    add_pkg() {
        local p="$1"
        [ -n "$p" ] || return 0
        if [ -z "${PKG_SEEN[$p]:-}" ]; then
            PKG_SEEN[$p]=1
            pkg_list+=("$p")
        fi
    }
    need_cmd_pkg() {
        command -v "$1" >/dev/null 2>&1 || add_pkg "$2"
    }
    need_cmd_pkg python3 python
    need_cmd_pkg curl curl
    need_cmd_pkg tar tar
    need_cmd_pkg gzip gzip
    need_cmd_pkg flock util-linux
    need_cmd_pkg ffmpeg ffmpeg
    need_cmd_pkg ffprobe ffmpeg
    need_cmd_pkg sqlite3 sqlite
    need_cmd_pkg fc-list fontconfig-utils
    if ! command -v chromium-browser >/dev/null 2>&1 && ! command -v chromium >/dev/null 2>&1; then
        add_pkg chromium
    fi
    if [ "$NO_SERVICE" != "1" ] && { ! command -v sv >/dev/null 2>&1 || ! command -v runsvdir >/dev/null 2>&1; }; then
        add_pkg termux-services
    fi

    if [ "$SKIP_DEPS" = "1" ] || [ "$SANDBOX_MODE" = "1" ]; then
        if [ "${#pkg_list[@]}" -gt 0 ]; then
            say "  已跳过 pkg 自动安装（当前缺：${pkg_list[*]}），继续做工具检查。"
        else
            say "  运行组件已齐全。"
        fi
    elif [ "${#pkg_list[@]}" -gt 0 ]; then
        if command -v pkg >/dev/null 2>&1; then
            say "  需要补装：${pkg_list[*]}（使用 Termux 官方 pkg 非交互安装）"
            export DEBIAN_FRONTEND=noninteractive
            if ! pkg install -y -o Dpkg::Options::=--force-confold "${pkg_list[@]}" </dev/null 9>&-; then
                if [ -n "${PKG_SEEN[chromium]:-}" ]; then
                    warn "chromium 首次安装失败，可能是缺 x11 软件源；正在补 x11-repo 后重试…"
                    pkg install -y x11-repo </dev/null 9>&- >/dev/null 2>&1 || true
                    pkg install -y -o Dpkg::Options::=--force-confold "${pkg_list[@]}" </dev/null 9>&- || warn "部分组件 pkg 安装未成功，稍后列出缺失项。"
                else
                    warn "pkg 安装部分组件失败（通常是网络或软件源问题），将继续安装知微本体并复查必需工具。"
                fi
            fi
        else
            warn "找不到 Termux 的 pkg 命令，跳过自动安装组件。"
        fi
    else
        say "  运行组件已齐全，无需安装新包。"
    fi

    for c in python3 curl tar gzip; do
        command -v "$c" >/dev/null 2>&1 || fail "缺少基础命令 $c，且自动安装未成功。请先在 Termux 里手动运行：pkg install $c"
    done
    if ! command -v flock >/dev/null 2>&1; then
        fail "缺少 flock 命令（util-linux 包），无法保证并发安装互斥。请运行：pkg install util-linux"
    fi

    if [ "$SKIP_DEPS" != "1" ] && [ "$SANDBOX_MODE" != "1" ] && command -v fc-list >/dev/null 2>&1; then
        if [ -z "$(fc-list :lang=zh 2>/dev/null | head -n 1)" ]; then
            say "  没检测到中文字体，正在下载一份思源黑体（Noto Sans CJK）供卡片与截图使用…"
            fdir="$PREFIX_DIR/share/fonts/acumen"
            mkdir -p -- "$fdir" 2>/dev/null || true
            ftmp="$tmp/NotoSansCJKsc-Regular.otf"
            fgot=0
            for furl in "https://gh-proxy.com/https://raw.githubusercontent.com/notofonts/noto-cjk/main/Sans/OTF/SimplifiedChinese/NotoSansCJKsc-Regular.otf" "https://cdn.jsdelivr.net/gh/notofonts/noto-cjk@main/Sans/OTF/SimplifiedChinese/NotoSansCJKsc-Regular.otf" "https://raw.githubusercontent.com/notofonts/noto-cjk/main/Sans/OTF/SimplifiedChinese/NotoSansCJKsc-Regular.otf"; do
                if curl -fL -sS --proto '=https' --proto-redir '=https' --connect-timeout 8 --max-time 180 -o "$ftmp.part" "$furl" </dev/null 9>&- && [ "$(stat -c %s "$ftmp.part" 2>/dev/null || echo 0)" -gt 1000000 ]; then
                    mv -f "$ftmp.part" "$fdir/NotoSansCJKsc-Regular.otf" && chmod 0644 "$fdir/NotoSansCJKsc-Regular.otf" && fgot=1
                    break
                fi
            done
            if [ "$fgot" = "1" ]; then
                command -v fc-cache >/dev/null 2>&1 && fc-cache -f >/dev/null 2>&1 || true
                ok "中文字体已装好"
            else
                warn "中文字体下载没成功（不影响聊天，只可能影响部分卡片图的中文显示），可联网后重跑本脚本补齐。"
            fi
        fi
    fi

    # ================= 2/7 准备安装包 =================
    step "2/7 正在准备知微安装包并校验完整性…"

    sha256_file() {
        python3 -c 'import hashlib,sys
h=hashlib.sha256()
with open(sys.argv[1],"rb") as f:
    for b in iter(lambda: f.read(1024*1024), b""):
        h.update(b)
print(h.hexdigest())' "$1"
    }

    safe_extract_tar() {
        python3 - "$1" "$2" <<'PY'
import os, sys, tarfile
src, dst = sys.argv[1], sys.argv[2]
os.makedirs(dst, exist_ok=True)
with tarfile.open(src, "r:*") as tf:
    members = tf.getmembers()
    for m in members:
        name = m.name
        parts = name.replace("\\", "/").split("/")
        if name.startswith("/") or any(p == ".." for p in parts):
            raise SystemExit("unsafe tar member path: " + name)
    tf.extractall(dst, members=members, filter="data")
PY
    }

    find_payload_root() {
        python3 - "$1" <<'PY'
import os, sys
base = sys.argv[1]
def score(d):
    s = 0
    try:
        entries = os.listdir(d)
    except Exception:
        return -1
    for e in entries:
        full = os.path.join(d, e)
        if e == "packages" and os.path.isdir(full) and any(x.endswith(".apkg") for x in os.listdir(full)):
            s += 4
        elif e == "console-assets" and os.path.isfile(os.path.join(full, "bundle.json")):
            s += 3
        elif e == "build-meta.json" and os.path.isfile(full):
            s += 2
        elif e == "bin" and os.path.isfile(os.path.join(full, "acumen")):
            s += 3
        elif not e.endswith((".apkg", ".json", ".md", ".txt", ".tar.gz")) and os.path.isfile(full):
            try:
                with open(full, "rb") as f:
                    if f.read(4) == b"\x7fELF":
                        s += 3
            except Exception:
                pass
    return s
cands = [(score(base), 0, base)]
for root, dirs, files in os.walk(base):
    depth = root[len(base):].count(os.sep)
    if depth > 3:
        dirs[:] = []
        continue
    dirs[:] = [d for d in dirs if not d.startswith(".") and d not in ("packages", "console-assets", "docs", "repo", "targets", "metadata")]
    for d in list(dirs):
        full = os.path.join(root, d)
        cands.append((score(full), -(depth + 1), full))
cands.sort(key=lambda x: (x[0], x[1]), reverse=True)
best = cands[0]
if best[0] < 2:
    raise SystemExit("离线目录结构不认识")
print(best[2])
PY
    }

    find_host_binary() {
        python3 - "$1" <<'PY'
import json, os, re, subprocess, sys
d = sys.argv[1]
names = []
try:
    meta = json.load(open(os.path.join(d, "build-meta.json"), encoding="utf-8"))
    h = meta.get("host")
    if isinstance(h, str) and "/" not in h and h:
        names.append(os.path.join(d, h))
except Exception:
    pass
names.extend([os.path.join(d, "acumen"), os.path.join(d, "bin", "acumen")])
try:
    for e in sorted(os.listdir(d)):
        if e.startswith("acumen") and not e.endswith((".apkg", ".json", ".gz", ".tar")) and e != "acumen-ctl":
            names.append(os.path.join(d, e))
except Exception:
    pass
seen = set()
for p in names:
    if p in seen or not os.path.isfile(p):
        continue
    seen.add(p)
    try:
        with open(p, "rb") as f:
            if f.read(4) != b"\x7fELF":
                continue
        try:
            os.chmod(p, 0o755)
        except Exception:
            pass
        r = subprocess.run([p, "version"], stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=20)
        out = (r.stdout or "") + "\n" + (r.stderr or "")
        m = re.search(r"acumen\s+(\d+\.\d+\.\d+(?:[-.][A-Za-z0-9.]+)?)", out)
        if r.returncode == 0 and m:
            print(p + "\t" + m.group(1))
            raise SystemExit(0)
    except SystemExit:
        raise
    except Exception:
        continue
raise SystemExit("找不到可正常运行的宿主 ELF 二进制")
PY
    }

    PAYLOAD_DIR=""
    STAGE_HOST_BIN=""
    STAGE_VER=""
    APKG_STAGE="$tmp/apkg"
    safe_rmdir "$APKG_STAGE" || true
    mkdir -p -- "$APKG_STAGE"
    CONSOLE_SRC=""

    prepare_staging_from_dir() {
        local cand="$1" strict="$2" info
        PAYLOAD_DIR="$(find_payload_root "$cand")" || return 1
        info="$(find_host_binary "$PAYLOAD_DIR")" || return 1
        STAGE_HOST_BIN="${info%%$'\t'*}"
        STAGE_VER="${info#*$'\t'}"
        if [ "$strict" = "1" ] && [ "$STAGE_VER" != "$VERSION" ]; then
            warn "这个源里的宿主版本是 $STAGE_VER，不是我们要的 $VERSION（可能是镜像缓存了旧包），换下一个源…"
            return 1
        fi
        safe_rmdir "$APKG_STAGE" || true
        mkdir -p -- "$APKG_STAGE" || return 1
        local idx=0 f base
        while IFS= read -r f; do
            [ -n "$f" ] || continue
            base=$(basename -- "$f")
            idx=$((idx + 1))
            ln -sf -- "$f" "$APKG_STAGE/$(printf '%03d' "$idx")_${base}" || return 1
        done < <(python3 - "$PAYLOAD_DIR" <<'PY'
import os, sys
d = sys.argv[1]
found = []
pkg_dir = os.path.join(d, "packages")
if os.path.isdir(pkg_dir):
    for f in sorted(os.listdir(pkg_dir)):
        full = os.path.join(pkg_dir, f)
        if f.endswith(".apkg") and os.path.isfile(full):
            found.append(full)
if not found:
    for f in sorted(os.listdir(d)):
        full = os.path.join(d, f)
        if f.endswith(".apkg") and os.path.isfile(full):
            found.append(full)
for x in found:
    print(x)
PY
)
        CONSOLE_SRC=""
        local cd_cand
        for cd_cand in "$PAYLOAD_DIR/console-assets" "$PAYLOAD_DIR/console" "$PAYLOAD_DIR/assets"; do
            if [ -f "$cd_cand/bundle.json" ]; then CONSOLE_SRC="$cd_cand"; break; fi
        done
        if [ "$SKIP_CONSOLE" != "1" ] && [ -z "$CONSOLE_SRC" ]; then
            if [ "$PRE_EXISTING" = "1" ] && [ -f "$ROOT/resources/console/bundle.json" ]; then
                warn "包里没带新控制台资源，将沿用当前实例已有的控制台资源。"
            else
                warn "安装包里没找到签名控制台资源（console-assets/bundle.json），全新安装后网页面板将无法打开。"
                return 1
            fi
        fi
        ok "安装包已就绪（宿主版本 $STAGE_VER，插件包 $idx 个）"
        return 0
    }

    curl_get() {
        local url="$1" out="$2" max_bytes="$3" speed_limit="$4" speed_time="$5" max_time="$6"
        local pargs=()
        case "$url" in
            http://127.0.0.1:*|http://localhost:*|http://\[::1\]:*) ;;
            *) pargs=(--proto '=https' --proto-redir '=https') ;;
        esac
        curl -fL -sS "${pargs[@]}" --connect-timeout "${ACUMEN_CONNECT_TIMEOUT:-8}" --max-time "$max_time" --speed-limit "$speed_limit" --speed-time "$speed_time" --max-filesize "$max_bytes" -o "$out" "$url" </dev/null 9>&-
    }

    source_roots_for_sums() {
        local m
        if [ -n "${ACUMEN_RELEASE_DIR:-}" ]; then
            printf 'dir\t%s\n' "${ACUMEN_RELEASE_DIR%/}"
        fi
        for m in "${MIRRORS[@]}"; do
            [ -n "$m" ] || continue
            m="${m%/}"
            printf 'root\t%s\n' "$m"
        done
        printf 'dir\t%s\n' "$GITHUB_RELEASE_BASE/v$VERSION"
        if [ "$SANDBOX_MODE" != "1" ] && [ "${ACUMEN_DISABLE_DEFAULT_MIRRORS:-0}" != "1" ]; then
            printf 'root\t%s\n' "https://120.26.241.127/bot-updates/acumen-v3"
            printf 'proxy\t%s\n' "https://gh-proxy.com/"
            printf 'proxy\t%s\n' "https://ghfast.top/"
        fi
    }

    fetch_sums_from_root() {
        local kind="$1" base="$2" out="$3" u fname
        for fname in "SHA256SUMS-$VERSION.txt" "SHA256SUMS"; do
            local urls=()
            case "$kind" in
                dir) urls=("$base/$fname") ;;
                root)
                    urls=("$base/$fname" "$base/v$VERSION/$fname")
                    case "$base" in *127.0.0.1*|*localhost*) ;; *) urls+=("$base/https://github.com/araea/acumen/releases/download/v$VERSION/$fname") ;; esac
                    ;;
                proxy) urls="${base%/}/https://github.com/araea/acumen/releases/download/v$VERSION/$fname"; urls=("$urls") ;;
            esac
            for u in "${urls[@]}"; do
                if curl_get "$u" "$out.part" 2097152 0 0 "${ACUMEN_META_MAX_TIME:-25}" && [ -s "$out.part" ]; then
                    if python3 - "$out.part" <<'PY'
import re, sys
txt = open(sys.argv[1], encoding="utf-8").read()
ok = 0
for line in txt.splitlines():
    line = line.strip()
    if not line or line.startswith("#"):
        continue
    if re.match(r"^[0-9a-fA-F]{64}\s+\*?.+$", line):
        ok += 1
raise SystemExit(0 if ok > 0 else 1)
PY
                    then
                        mv -f "$out.part" "$out"
                        return 0
                    fi
                fi
            done
        done
        return 1
    }

    url_for_archive_in_root() {
        local kind="$1" base="$2" arc="$3"
        case "$kind" in
            dir) printf '%s/%s\n' "$base" "$arc" ;;
            root)
                printf '%s/%s\n' "$base" "$arc"
                printf '%s/v%s/%s\n' "$base" "$VERSION" "$arc"
                case "$base" in *127.0.0.1*|*localhost*) ;; *) printf '%s/https://github.com/araea/acumen/releases/download/v%s/%s\n' "$base" "$VERSION" "$arc" ;; esac
                ;;
            proxy) printf '%s/https://github.com/araea/acumen/releases/download/v%s/%s\n' "${base%/}" "$VERSION" "$arc" ;;
        esac
    }

    sums_value_for() {
        python3 - "$1" "$2" <<'PY'
import re, sys
want = sys.argv[2]
for line in open(sys.argv[1], encoding="utf-8").read().splitlines():
    m = re.match(r"^\s*([0-9a-fA-F]{64})\s+\*?(.+?)\s*$", line)
    if m and m.group(2) == want:
        print(m.group(1).lower())
        raise SystemExit(0)
raise SystemExit(1)
PY
    }

    download_host_gz_and_repo() {
        local kind="$1" base="$2" sums="$3"
        local hgz repo_arc u ok_dl=0
        hgz=$(python3 - "$sums" <<'PY'
import re, sys
for l in open(sys.argv[1]):
    m = re.match(r"^[0-9a-fA-F]{64}\s+\*?(.+?)\s*$", l.strip())
    if m:
        k = m.group(1)
        if k.endswith(".gz") and "offline" not in k and "repo" not in k and "sdk" not in k and "aarch64" in k:
            print(k); break
PY
)
        repo_arc=$(python3 - "$sums" <<'PY'
import re, sys
for l in open(sys.argv[1]):
    m = re.match(r"^[0-9a-fA-F]{64}\s+\*?(.+?)\s*$", l.strip())
    if m:
        k = m.group(1)
        if "repo" in k and k.endswith(".tar.gz"):
            print(k); break
PY
)
        [ -n "$hgz" ] || return 1
        local hdir="$tmp/hgz-fallback"
        mkdir -p -- "$hdir"
        local hsha
        hsha=$(sums_value_for "$sums" "$hgz" || true)
        [ -n "$hsha" ] || return 1
        while IFS= read -r u; do
            if curl_get "$u" "$hdir/$hgz" 536870912 "${ACUMEN_SPEED_LIMIT:-32768}" "${ACUMEN_SPEED_TIME:-20}" 600 && [ "$(sha256_file "$hdir/$hgz")" = "$hsha" ]; then
                ok_dl=1; break
            fi
        done < <(url_for_archive_in_root "$kind" "$base" "$hgz")
        [ "$ok_dl" = "1" ] || return 1
        gzip -dc -- "$hdir/$hgz" > "$hdir/acumen" 2>/dev/null || return 1
        chmod 0755 "$hdir/acumen"
        STAGE_HOST_BIN="$hdir/acumen"
        STAGE_VER=$("$STAGE_HOST_BIN" version 2>/dev/null </dev/null | awk '{print $NF}')
        if [ "$STAGE_VER" != "$VERSION" ]; then warn "宿主版本 $STAGE_VER 与目标 $VERSION 不一致，换源。"; return 1; fi
        PAYLOAD_DIR="$hdir"
        CONSOLE_SRC=""
        if [ -n "$repo_arc" ]; then
            local rsha rok=0
            rsha=$(sums_value_for "$sums" "$repo_arc" || true)
            while IFS= read -r u; do
                if curl_get "$u" "$hdir/repo.tar.gz" 2147483648 "${ACUMEN_SPEED_LIMIT:-32768}" "${ACUMEN_SPEED_TIME:-20}" 900 && { [ -z "$rsha" ] || [ "$(sha256_file "$hdir/repo.tar.gz")" = "$rsha" ]; }; then
                    rok=1; break
                fi
            done < <(url_for_archive_in_root "$kind" "$base" "$repo_arc")
            if [ "$rok" = "1" ] && safe_extract_tar "$hdir/repo.tar.gz" "$hdir/repo-ex"; then
                local idx=0 f
                while IFS= read -r f; do
                    idx=$((idx + 1))
                    ln -sf "$f" "$APKG_STAGE/$(printf '%03d' "$idx")_$(basename "$f")"
                done < <(find "$hdir/repo-ex" -type f -name '*.apkg' | sort)
            fi
        fi
        ok "安装包已就绪（宿主版本 $STAGE_VER）"
        return 0
    }

    download_online() {
        local sums_file="$tmp/SHA256SUMS.txt"
        local kind base arc asha
        while IFS=$'\t' read -r kind base; do
            [ -n "$base" ] || continue
            say "  正在从来源获取发布校验清单：$base"
            rm -f -- "$sums_file" "$sums_file.part" 2>/dev/null || true
            if ! fetch_sums_from_root "$kind" "$base" "$sums_file"; then
                warn "这个来源拿不到发布清单 SHA256SUMS，换下一个来源…"
                continue
            fi
            arc=$(python3 - "$sums_file" <<'PY'
import re, sys
off = []
for l in open(sys.argv[1]):
    m = re.match(r"^\s*([0-9a-fA-F]{64})\s+\*?(.+?)\s*$", l.strip())
    if m and "offline" in m.group(2) and m.group(2).endswith(".tar.gz"):
        off.append(m.group(2))
off.sort()
print(off[0] if off else "")
PY
)
            if [ -z "$arc" ]; then
                say "  来源没有整包离线 tar，尝试宿主压缩包与仓库包…"
                if download_host_gz_and_repo "$kind" "$base" "$sums_file"; then
                    return 0
                fi
                warn "这个来源下载宿主/仓库包失败，换下一个来源…"
                continue
            fi
            asha=$(sums_value_for "$sums_file" "$arc" || true)
            if [ -z "$asha" ]; then
                warn "清单里找不到离线包的哈希，换源…"
                continue
            fi
            local u dlf real_sha ex
            while IFS= read -r u; do
                [ -n "$u" ] || continue
                dlf="$tmp/download-offline.tar.gz"
                rm -f -- "$dlf" 2>/dev/null || true
                say "  正在下载离线安装包（自动核对 SHA-256，低速或失败自动换源）…"
                if curl_get "$u" "$dlf" 2147483648 "${ACUMEN_SPEED_LIMIT:-32768}" "${ACUMEN_SPEED_TIME:-20}" "${ACUMEN_MAX_TIME:-900}"; then
                    real_sha="$(sha256_file "$dlf")"
                    if [ "$real_sha" != "$asha" ]; then
                        warn "下载包 SHA-256 校验不一致（文件可能被篡改或损坏），换源重下！"
                        continue
                    fi
                    ex=$(mktemp -d "$tmp/extract.XXXXXX") || continue
                    if ! safe_extract_tar "$dlf" "$ex"; then
                        warn "离线包解压失败（压缩包损坏），换源重下…"
                        safe_rmdir "$ex" || true
                        continue
                    fi
                    if prepare_staging_from_dir "$ex" 1; then
                        return 0
                    fi
                    warn "离线包内容与目标版本 $VERSION 不符，换源重下…"
                else
                    warn "下载中断或速度过慢，自动换下一个地址…"
                fi
            done < <(url_for_archive_in_root "$kind" "$base" "$arc")
            warn "这个来源的离线包校验未通过，换下一个来源…"
        done < <(source_roots_for_sums)
        return 1
    }

    if [ -n "$OFFLINE_DIR" ] || [ -n "$OFFLINE_TAR" ]; then
        if [ -n "$OFFLINE_TAR" ]; then
            [ -f "$OFFLINE_TAR" ] || fail "找不到离线安装包文件：$OFFLINE_TAR"
            python3 - "$OFFLINE_TAR" <<'PY' || fail "离线压缩包 SHA-256 与旁边的 SHA256SUMS 对不上，文件可能下载不完整。"
import hashlib, os, re, sys
tar = sys.argv[1]
d = os.path.dirname(os.path.abspath(tar))
base = os.path.basename(tar)
want = None
for f in sorted(os.listdir(d)):
    if f.startswith("SHA256SUMS"):
        for line in open(os.path.join(d, f), encoding="utf-8", errors="replace"):
            m = re.match(r"^\s*([0-9a-fA-F]{64})\s+\*?(.+?)\s*$", line)
            if m and m.group(2) == base:
                want = m.group(1).lower()
if want is None:
    raise SystemExit(0)
h = hashlib.sha256()
with open(tar, "rb") as fp:
    for b in iter(lambda: fp.read(1024 * 1024), b""):
        h.update(b)
raise SystemExit(0 if h.hexdigest() == want else 1)
PY
            ex_off="$tmp/offline-tar-ex"
            mkdir -p -- "$ex_off"
            safe_extract_tar "$OFFLINE_TAR" "$ex_off" || fail "离线安装包解压失败：$OFFLINE_TAR"
            prepare_staging_from_dir "$ex_off" 0 || fail "离线安装包内容不完整（缺可执行宿主或签名控制台资源），未做任何替换。"
        else
            [ -d "$OFFLINE_DIR" ] || fail "找不到离线目录：$OFFLINE_DIR"
            OFFLINE_DIR="$(cd -- "$OFFLINE_DIR" && pwd -P)" || fail "无法进入离线目录"
            odir="$OFFLINE_DIR"
            if ! find_payload_root "$odir" >/dev/null 2>&1; then
                tars=()
                while IFS= read -r t; do [ -n "$t" ] && tars+=("$t"); done < <(find "$odir" -maxdepth 2 -type f -name '*offline*.tar.gz' | sort)
                if [ "${#tars[@]}" -eq 1 ]; then
                    say "  离线目录里检测到离线压缩包 $(basename "${tars[0]}")，正在解压…"
                    ex_off="$tmp/offline-dir-tar-ex"
                    mkdir -p -- "$ex_off"
                    safe_extract_tar "${tars[0]}" "$ex_off" || fail "离线压缩包解压失败"
                    odir="$ex_off"
                fi
            fi
            prepare_staging_from_dir "$odir" 0 || fail "离线目录里找不到完整可用的宿主二进制与资源（$OFFLINE_DIR）。"
        fi
    else
        download_online || fail "所有下载源都没能拿到校验通过的知微 $VERSION 安装包。请检查网络，加 --mirror 指定镜像，或下载 offline.tar.gz 后用 --offline-dir 离线安装。"
    fi

    python3 - "$ROOT" "$STAGE_HOST_BIN" "$APKG_STAGE" <<'PY' || fail "存储空间不足：请清理手机空间后再安装（现有数据未改动）。"
import os, sys
root, host, apkg_dir = sys.argv[1], sys.argv[2], sys.argv[3]
need = os.path.getsize(host) * 2 + 256 * 1024 * 1024
try:
    for fn in os.listdir(apkg_dir):
        p = os.path.join(apkg_dir, fn)
        if os.path.isfile(p):
            need += os.path.getsize(p)
except Exception:
    pass
st = os.statvfs(root)
free = st.f_bavail * st.f_frsize
print(f"  空间预检：可用约 {free // (1024*1024)} MB，本次至少需要约 {need // (1024*1024)} MB")
raise SystemExit(0 if free >= need else 1)
PY

    # ================= 3/7 备份、原子替换与安装签名包 =================
    step "3/7 正在备份现有文件并原子安装（失败会自动回滚）…"
    ts_bak="$(date '+%Y%m%d-%H%M%S' 2>/dev/null || echo "now")"
    backup_dir="$ROOT/backups/pre-install-$ts_bak"
    if [ -e "$backup_dir" ]; then backup_dir="$backup_dir-$$"; fi
    mkdir -p -- "$backup_dir" && chmod 700 "$backup_dir" || fail "无法创建安装前备份目录 $backup_dir"

    if [ -f "$ROOT/bin/acumen" ]; then cp -p -- "$ROOT/bin/acumen" "$backup_dir/acumen" || fail "备份旧宿主失败"; fi
    if [ -f "$ROOT/config.toml" ]; then cp -p -- "$ROOT/config.toml" "$backup_dir/config.toml" || fail "备份旧配置失败"; fi
    if [ -f "$ROOT/state/packages.json" ]; then cp -p -- "$ROOT/state/packages.json" "$backup_dir/packages.json" || fail "备份包状态失败"; fi
    if [ -f "$ROOT/trust/trust-root.json" ]; then cp -p -- "$ROOT/trust/trust-root.json" "$backup_dir/trust-root.json" || true; fi
    if [ -d "$ROOT/resources/console" ]; then
        cp -a -- "$ROOT/resources/console" "$backup_dir/console-dir" || fail "备份控制台资源失败，未开始替换。"
    fi
    if [ -d "$SVC" ]; then
        if [ -f "$SVC/run" ]; then cp -p -- "$SVC/run" "$backup_dir/runit-run" || true; fi
        if [ -f "$SVC/finish" ]; then cp -p -- "$SVC/finish" "$backup_dir/runit-finish" || true; fi
        if [ -f "$SVC/log/run" ]; then cp -p -- "$SVC/log/run" "$backup_dir/runit-log-run" || true; fi
    fi
    python3 - "$ROOT/packages" "$backup_dir/pkg-dirs.txt" <<'PY' || fail "记录包目录快照失败，未开始替换。"
import os, sys
pkg_root, out = sys.argv[1], sys.argv[2]
lines = []
if os.path.isdir(pkg_root):
    for pid in sorted(os.listdir(pkg_root)):
        pdir = os.path.join(pkg_root, pid)
        if pid.startswith(".") or not os.path.isdir(pdir):
            continue
        for ver in sorted(os.listdir(pdir)):
            if os.path.isdir(os.path.join(pdir, ver)):
                lines.append(pid + "/" + ver)
open(out, "w", encoding="utf-8").write("\n".join(lines) + ("\n" if lines else ""))
PY

    PKG_LIST_FILE="$tmp/pkg-list.txt"
    EXPECTED_JSON="$tmp/expected-pkgs.json"
    python3 - "$APKG_STAGE" "$PKG_LIST_FILE" "$EXPECTED_JSON" <<'PY'
import glob, json, os, sys
apkg_dir, list_file, exp_file = sys.argv[1], sys.argv[2], sys.argv[3]
files = sorted(glob.glob(os.path.join(apkg_dir, "*.apkg")))
paths = []
expected = []
for f in files:
    real = os.path.realpath(f)
    if real not in paths:
        paths.append(real)
    try:
        with open(real, "rb") as fp:
            head = fp.read(12)
            if len(head) < 12:
                continue
            hlen = int.from_bytes(head[8:12], "big")
            hdr = json.loads(fp.read(hlen).decode("utf-8"))
            m = hdr.get("manifest", hdr)
            if isinstance(m, dict) and isinstance(m.get("id"), str):
                expected.append({"id": m["id"], "version": m.get("version", "")})
    except Exception:
        # 头损坏的包不跳过，让它进入 install --batch 由宿主验签拒绝并触发回滚
        continue
open(list_file, "w", encoding="utf-8").write("\n".join(paths) + ("\n" if paths else ""))
json.dump(expected, open(exp_file, "w", encoding="utf-8"))
PY

    mutated=1
    stop_service_graceful 20 || true

    mkdir -p -- "$ROOT/bin" || fail "无法创建 $ROOT/bin"
    cp -L -- "$STAGE_HOST_BIN" "$ROOT/bin/acumen.new.$$" || fail "复制新宿主二进制到实例目录失败"
    chmod 0755 "$ROOT/bin/acumen.new.$$" || fail "设置新二进制可执行权限失败"
    "$ROOT/bin/acumen.new.$$" version </dev/null 9>&- >/dev/null 2>&1 || fail "新宿主二进制在本机无法运行（架构或系统库不符）"
    mv -f -- "$ROOT/bin/acumen.new.$$" "$ROOT/bin/acumen" || fail "原子替换宿主二进制失败"
    ok "宿主二进制已原子替换（$("$ROOT/bin/acumen" version </dev/null 9>&- 2>/dev/null)）"

    TRUST_TO_WRITE=""
    if [ -n "$TRUST_FILE_OVERRIDE" ]; then
        [ -f "$TRUST_FILE_OVERRIDE" ] || fail "指定的信任根文件不存在：$TRUST_FILE_OVERRIDE"
        TRUST_TO_WRITE="$(cat "$TRUST_FILE_OVERRIDE")"
    elif [ ! -f "$ROOT/trust/trust-root.json" ]; then
        TRUST_TO_WRITE="$TRUST_ROOT_JSON"
    fi
    if [ -n "$TRUST_TO_WRITE" ]; then
        mkdir -p -- "$ROOT/trust"
        printf '%s' "$TRUST_TO_WRITE" > "$ROOT/trust/trust-root.json.tmp.$$" || fail "写入信任根失败"
        if ! python3 - "$ROOT/trust/trust-root.json.tmp.$$" "$TRUST_ROOT_JSON" <<'PY'
import json, sys
cand = json.load(open(sys.argv[1], encoding="utf-8"))
base = json.loads(sys.argv[2])
assert isinstance(cand.get("publishers"), dict) and cand["publishers"], "publishers missing"
assert cand.get("bootstrap_public") == base.get("bootstrap_public"), "bootstrap mismatch"
PY
        then
            rm -f -- "$ROOT/trust/trust-root.json.tmp.$$"
            fail "信任根 bootstrap 公钥与内嵌官方信任根不一致，拒绝安装（防止替换信任根伪造签名包）。"
        fi
        mv -f -- "$ROOT/trust/trust-root.json.tmp.$$" "$ROOT/trust/trust-root.json" || fail "原子写入信任根失败"
        chmod 0644 "$ROOT/trust/trust-root.json" || true
    fi

    host_cli init --root "$ROOT" >"$tmp/init.out" 2>"$tmp/init.err" || { tail -n 10 "$tmp/init.err" >&2; fail "初始化实例失败"; }

    apkg_total=$(wc -l < "$PKG_LIST_FILE" 2>/dev/null | tr -d ' ')
    apkg_total="${apkg_total:-0}"
    if [ "$apkg_total" -gt 0 ]; then
        step "4/7 正在批量验签并安装 $apkg_total 个插件包…"
        if ! timeout 300 "$ROOT/bin/acumen" install --batch "$PKG_LIST_FILE" --root "$ROOT" </dev/null 9>&- >"$tmp/install.out" 2>"$tmp/install.err"; then
            warn "宿主拒绝了本次插件包安装（验签失败、包损坏或平台不符）。原因摘录："
            tail -n 8 "$tmp/install.err" | sed -E 's/([?&]t=)[A-Za-z0-9_-]+/\1<redacted>/g' >&2 || true
            fail "插件包验签/安装失败，立即停止并自动回滚。"
        fi
        host_cli list --root "$ROOT" >"$tmp/list.json" 2>"$tmp/list.err" || fail "读取已安装插件列表失败"
        if ! python3 - "$EXPECTED_JSON" "$tmp/list.json" <<'PY'
import json, sys
exp = json.load(open(sys.argv[1], encoding="utf-8"))
lst = json.load(open(sys.argv[2], encoding="utf-8"))
got = set((p.get("id"), p.get("version")) for p in lst.get("packages", []))
missing = [(e["id"], e["version"]) for e in exp if (e["id"], e["version"]) not in got]
if missing:
    print("missing after batch install:", missing[:10], file=sys.stderr)
    raise SystemExit(1)
print("  已核对 %d 个签名插件包全部按预期版本落盘。" % len(exp))
PY
        then
            fail "插件批量安装后核对发现包缺失或版本不符，立即回滚。"
        fi
    else
        warn "离线包内没有 .apkg 插件包，本次只安装/更新宿主与控制台（已有插件保持不变）。"
    fi

    if [ "$SKIP_CONSOLE" != "1" ] && [ -n "$CONSOLE_SRC" ]; then
        if ! host_cli assets install --src "$CONSOLE_SRC" --root "$ROOT" >"$tmp/assets.out" 2>"$tmp/assets.err"; then
            tail -n 8 "$tmp/assets.err" >&2 || true
            fail "签名控制台资源安装/验签失败，自动回滚。"
        fi
        ok "签名控制台资源已安装"
    fi

    if [ "$MIGRATE_V1" = "1" ] && [ "$V1_ACTIVE" = "1" ]; then
        step "4.5/7 正在迁移旧版 1.x 的配置、插件数据与聊天记录…"
        if ! ACUMEN_MIGRATE_DISCARD_OLD=1 "$ROOT/bin/acumen" migrate --auto --from "$V1_STAGE" --root "$ROOT" --no-rollback </dev/null 9>&- >"$tmp/migrate.out" 2>"$tmp/migrate.err"; then
            tail -n 12 "$tmp/migrate.err" | sed -E 's/([?&]t=)[A-Za-z0-9_-]+/\1<redacted>/g' >&2 || true
            tail -n 12 "$tmp/migrate.out" | sed -E 's/([?&]t=)[A-Za-z0-9_-]+/\1<redacted>/g' >&2 || true
            fail "旧版 1.x 迁移失败，正在恢复旧版目录与配置。"
        fi
        if ! host_cli migrate --verify --root "$ROOT" >"$tmp/migrate-verify.json" 2>"$tmp/migrate-verify.err"; then
            cat "$tmp/migrate-verify.json" "$tmp/migrate-verify.err" 2>/dev/null | tail -n 15 >&2 || true
            fail "迁移后一致性核验未通过，正在恢复旧版目录与配置。"
        fi
        if ! python3 - "$tmp/migrate-verify.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1], encoding="utf-8"))
if d.get("ok") is not True:
    for c in d.get("checks", []):
        if not c.get("ok"):
            print(f"  {c.get('name')}: {c.get('detail')}", file=sys.stderr)
    raise SystemExit(1)
PY
        then
            fail "迁移后核验报告包含失败项，正在恢复旧版目录与配置。"
        fi
        python3 - "$ROOT" <<'PY' || true
import glob, json, os, sys
root = sys.argv[1]
for path in sorted(glob.glob(os.path.join(root, "migration", "*", "report.json"))):
    try:
        rep = json.load(open(path, encoding="utf-8"))
    except Exception:
        continue
    imp = rep.get("history_import") or {}
    imported = imp.get("imported_rows") if isinstance(imp, dict) else None
    features = rep.get("features") or []
    migrated = [f.get("id") for f in features if f.get("status") == "migrated"]
    builtin = [f.get("id") for f in features if f.get("status") == "builtin"]
    print(f"  配置节迁移：{len(migrated)} 个插件{('（' + '、'.join(migrated[:10]) + ('…' if len(migrated) > 10 else '') + '）') if migrated else ''}；内化系统模块 {len(builtin)} 个，不保留旧配置副本")
    if imported is not None:
        print(f"  聊天记录承接：{imported} 条已导入新版数据库")
    notes = rep.get("target_conversions") or []
    for n in notes[:4]:
        print("  · " + str(n))
    warnings = rep.get("warnings") or []
    if warnings:
        print(f"  旧版字段提示（{len(warnings)} 项，不影响启动）：")
        for w in warnings[:6]:
            print("  · " + str(w)[:160])
PY
        MIGRATED_V1=1
        ok "旧版配置、插件数据与聊天记录已迁移并通过核验"
    fi

    # ================= 5/7 更新源与基础配置（保留已有配置与密钥） =================
    step "5/7 正在配置插件更新源并保留你的现有设置…"
    NEW_REPOS_JSON=$(python3 - "$ROOT/config.toml" "${TUF_REPOS[@]}" <<'PY'
import json, sys, tomllib
path = sys.argv[1]
with open(path, "rb") as f:
    cfg = tomllib.load(f)
repos = list((cfg.get("update") or {}).get("repositories") or [])
for r in sys.argv[2:]:
    if r and r not in repos:
        repos.append(r)
print(json.dumps(repos, ensure_ascii=False))
PY
)
    if [ -n "$NEW_REPOS_JSON" ]; then
        host_cli config set update.repositories "$NEW_REPOS_JSON" --root "$ROOT" >"$tmp/cfg-repo.out" 2>"$tmp/cfg-repo.err" || { tail -n 5 "$tmp/cfg-repo.err" >&2; fail "配置 update.repositories 失败"; }
        ok "插件更新源已配置（保留已有其它更新源）"
    fi

    if [ "$PRE_EXISTING" != "1" ] && [ "$MIGRATED_V1" != "1" ]; then
        host_cli config set command_prefix '["!"]' --root "$ROOT" >"$tmp/cfg-prefix.out" 2>"$tmp/cfg-prefix.err" || warn "设置默认指令前缀未生效（不影响启动）。"
    fi

    TARGET_PORT="$CONSOLE_PORT"
    if [ "$TARGET_PORT" = "0" ] && [ "$PRE_EXISTING" != "1" ]; then
        TARGET_PORT=$(python3 - "$ROOT/config.toml" <<'PY'
import socket, sys, tomllib
with open(sys.argv[1], "rb") as f:
    c = tomllib.load(f).get("console") or {}
port = int(c.get("port") or 7802)
def can_bind(p):
    s = socket.socket()
    try:
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 0)
        s.bind(("127.0.0.1", p))
        return True
    except Exception:
        return False
    finally:
        s.close()
if not can_bind(port):
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
print(port)
PY
)
        if [ -n "$TARGET_PORT" ] && [ "$TARGET_PORT" != "7802" ]; then
            say "  默认控制台端口已被其它程序占用，已自动改用空闲端口 $TARGET_PORT（用快捷方式「acumen-控制台」即可一键打开，不用记端口）。"
        fi
    fi
    if [ "$TARGET_PORT" != "0" ] && [ -n "$TARGET_PORT" ]; then
        host_cli config set console.port "$TARGET_PORT" --root "$ROOT" >"$tmp/cfg-port.out" 2>"$tmp/cfg-port.err" || fail "设置控制台端口失败：$TARGET_PORT"
    fi

    # ================= Satori QQ / 微信安全配对（只读探测，绝不发消息） =================
    QQ_EXPLICIT=0
    WX_EXPLICIT=0
    [ "$QQ_URL" != "http://127.0.0.1:3001" ] && QQ_EXPLICIT=1
    [ "$WX_URL" != "http://127.0.0.1:5601" ] && WX_EXPLICIT=1
    [ -n "${ACUMEN_QQ_SATORI_URL:-}" ] && QQ_EXPLICIT=1
    [ -n "${ACUMEN_WX_SATORI_URL:-}" ] && WX_EXPLICIT=1
    QQ_EXPLICIT=${QQ_EXPLICIT}
    WX_EXPLICIT=${WX_EXPLICIT}

    # 修正变量名大小写拼写：统一用大写变量
    QQ_EXPLICIT_FLAG="$QQ_EXPLICIT"
    WX_EXPLICIT_FLAG="$WX_EXPLICIT"
    QQ_EXPLICIT_FLAG="${QQ_EXPLICIT}"
    WX_EXPLICIT_FLAG="${WX_EXPLICIT}"

    INTERACTIVE=0
    if [ "$YES_MODE" != "1" ] && [ "$NONINTERACTIVE" != "1" ]; then
        if python3 -c 'import os; fd=os.open("/dev/tty", os.O_RDWR); os.close(fd)' >/dev/null 2>&1; then
            INTERACTIVE=1
        fi
    fi

    if [ "$NO_BOTS" != "1" ]; then
        step "正在联动本机 QQ / 微信 Satori 模块（自动读取端口与令牌，只读探测，绝不发消息）…"
        ACUMEN_SANDBOX_MODE="$SANDBOX_MODE" python3 - \
            "$ROOT/config.toml" "$QQ_URL" "$WX_URL" "$QQ_EXPLICIT_FLAG" "$WX_EXPLICIT_FLAG" "$INTERACTIVE" "$SANDBOX_MODE" \
            "$tmp/bots.json" "$tmp/satori-summary.json" <<'PY'
import http.client, json, os, select, subprocess, sys, termios, tomllib, urllib.parse

cfg_path, qq_url, wx_url = sys.argv[1], sys.argv[2], sys.argv[3]
qq_explicit = sys.argv[4] == "1"
wx_explicit = sys.argv[5] == "1"
interactive = sys.argv[6] == "1"
sandbox = sys.argv[7] == "1"
bots_out, summary_out = sys.argv[8], sys.argv[9]

forbid = set()
for x in os.environ.get("ACUMEN_FORBID_PORTS", "").split(","):
    x = x.strip()
    if x.isdigit():
        forbid.add(int(x))
if sandbox:
    forbid.update((3001, 5601))

with open(cfg_path, "rb") as f:
    raw_cfg = tomllib.load(f)
existing_bots = raw_cfg.get("bots") or []
if not isinstance(existing_bots, list):
    existing_bots = []

MODULES = {
    "satori_qq": {
        "label": "QQ 模块（知弦 satori-qq）",
        "module_name": "知弦 satori-qq",
        "default_url": "http://127.0.0.1:3001",
        "default_port": 3001,
        "file": "config.json",
        "json": True,
    },
    "satori_wx": {
        "label": "微信模块（知言 satori-wx）",
        "module_name": "知言 satori-wx",
        "default_url": "http://127.0.0.1:5601",
        "default_port": 5601,
        "file": "satori-wx.conf",
        "json": False,
    },
}
MODULE_STATES = None

def clean_display_url(url):
    try:
        u = urllib.parse.urlsplit(url if "://" in url else "http://" + url)
        host = u.hostname or "127.0.0.1"
        if ":" in host and not host.startswith("["):
            host = "[" + host + "]"
        port = (":" + str(u.port)) if u.port else ""
        path = u.path or ""
        return f"{u.scheme or 'http'}://{host}{port}{path}".rstrip("/")
    except Exception:
        return "(自定义地址)"

def parse_module_text(bid, text, state):
    if text is None:
        return
    if MODULES[bid]["json"]:
        try:
            value = json.loads(text)
        except Exception:
            state["readable"] = False
            return
        port = value.get("port")
        if isinstance(port, int) and 0 < port < 65536:
            state["port"] = port
        tok = value.get("token")
        if isinstance(tok, str) and tok.strip():
            state["token"] = tok.strip()
    else:
        for line in text.splitlines():
            line = line.strip()
            if not line or line.startswith("#") or "=" not in line:
                continue
            key, value = line.split("=", 1)
            key, value = key.strip(), value.strip()
            if key == "port" and value.isdigit() and 0 < int(value) < 65536:
                state["port"] = int(value)
            elif key == "token" and value:
                state["token"] = value

def read_modules():
    root = os.environ.get("ACUMEN_SATORI_MODULE_ROOT") or "/data/adb/modules"
    states = {bid: {"installed": False, "disabled": False, "readable": True, "port": None, "token": None} for bid in MODULES}
    need_su = False
    try:
        os.stat(root)
    except FileNotFoundError:
        return states
    except PermissionError:
        need_su = True
    if not need_su:
        for bid, spec in MODULES.items():
            d = os.path.join(root, bid)
            try:
                os.stat(d)
            except FileNotFoundError:
                continue
            except PermissionError:
                need_su = True
                break
            st = states[bid]
            st["installed"] = True
            try:
                st["disabled"] = os.path.exists(os.path.join(d, "disable"))
            except PermissionError:
                need_su = True
                break
            try:
                with open(os.path.join(d, spec["file"]), encoding="utf-8") as fp:
                    text = fp.read()
            except FileNotFoundError:
                text = None
            except PermissionError:
                need_su = True
                break
            except Exception:
                text = None
                st["readable"] = False
            parse_module_text(bid, text, st)
    if not need_su:
        return states
    def shq(s):
        return "'" + str(s).replace("'", "'\\''") + "'"
    parts = []
    for bid, spec in MODULES.items():
        parts.append(f"""printf '<<<ID:%s>>>\\n' {shq(bid)}
d={shq(root)}/{shq(bid)}
if [ ! -d \"$d\" ]; then printf '<<<MISSING>>>\\n'; continue; fi
printf '<<<INSTALLED>>>\\n'
[ -f \"$d/disable\" ] && printf '<<<DISABLED>>>\\n'
f=\"$d\"/{shq(spec['file'])}
if [ -f \"$f\" ]; then printf '<<<CONFIG>>>\\n'; cat \"$f\" 2>/dev/null; printf '\\n<<<END>>>\\n'; else printf '<<<NOCONFIG>>>\\n'; fi""")
    script = "\n".join(parts) + "\nexit 0"
    try:
        r = subprocess.run(["su", "-c", script], stdin=subprocess.DEVNULL, close_fds=True, capture_output=True, text=True, timeout=8)
        if r.returncode != 0:
            raise RuntimeError("su failed")
    except Exception:
        for st in states.values():
            st["readable"] = False
        return states
    cur = None
    in_cfg = False
    buf = []
    for line in (r.stdout or "").splitlines():
        t = line.strip()
        if t.startswith("<<<ID:") and t.endswith(">>>"):
            cur = t[6:-3]
            in_cfg = False
            buf = []
            continue
        if cur not in states:
            continue
        st = states[cur]
        if t == "<<<MISSING>>>":
            continue
        if t == "<<<INSTALLED>>>":
            st["installed"] = True
        elif t == "<<<DISABLED>>>":
            st["disabled"] = True
        elif t == "<<<NOCONFIG>>>":
            pass
        elif t == "<<<CONFIG>>>":
            in_cfg = True
            buf = []
        elif t == "<<<END>>>":
            in_cfg = False
            parse_module_text(cur, "\n".join(buf), st)
        elif in_cfg:
            buf.append(line)
    return states

def probe(base_url, token):
    """返回 OK / AUTH / BADTOKEN / OFFLINE。只调用只读 /v1/meta（回退 /v1/login.get），2 秒超时，绝不发消息。"""
    try:
        u = urllib.parse.urlsplit(base_url if "://" in base_url else "http://" + base_url)
        host = u.hostname or "127.0.0.1"
        port = u.port or (443 if u.scheme == "https" else 80)
        if port in forbid:
            return "OFFLINE"
        prefix = (u.path or "").rstrip("/")
        if prefix.endswith("/v1"):
            prefix = prefix[:-3]
        endpoints = [prefix + "/v1/meta", prefix + "/v1/login.get"]
        for ep in endpoints:
            conn_cls = http.client.HTTPSConnection if u.scheme == "https" else http.client.HTTPConnection
            conn = conn_cls(host, port, timeout=2.0)
            try:
                headers = {"Content-Type": "application/json", "User-Agent": "acumen-installer/3"}
                if token:
                    headers["Authorization"] = "Bearer " + token
                conn.request("POST", ep, body=b"{}", headers=headers)
                resp = conn.getresponse()
                body = resp.read(1048576)
                code = resp.status
            finally:
                conn.close()
            if 200 <= code < 300:
                try:
                    json.loads(body.decode("utf-8"))
                    return "OK"
                except Exception:
                    if body.strip():
                        return "OK"
                    return "OFFLINE"
            if code in (401, 403):
                if not token:
                    return "AUTH"
                return "BADTOKEN"
            if code in (404, 405) and ep != endpoints[-1]:
                continue
            return "OFFLINE"
        return "OFFLINE"
    except Exception:
        return "OFFLINE"

def ask_token_no_echo(label):
    """从 /dev/tty 关闭回显读取一行口令；超时或 EOF 视为跳过。绝不在终端回显口令。"""
    try:
        fd = os.open("/dev/tty", os.O_RDWR)
    except Exception:
        return None
    old = None
    try:
        old = termios.tcgetattr(fd)
        new = list(old)
        new[3] = new[3] & ~termios.ECHO
        termios.tcsetattr(fd, termios.TCSADRAIN, new)
        msg = f"请输入{label}的 Satori token（输入时不显示；直接回车跳过，稍后再填）："
        os.write(fd, msg.encode("utf-8"))
        buf = bytearray()
        while len(buf) < 2048:
            r, _, _ = select.select([fd], [], [], 120)
            if not r:
                break
            ch = os.read(fd, 1)
            if not ch:
                break
            if ch in (b"\n", b"\r"):
                break
            buf.extend(ch)
        os.write(fd, b"\n")
        return bytes(buf).decode("utf-8", "replace").strip()
    except Exception:
        return None
    finally:
        if old is not None:
            try:
                termios.tcsetattr(fd, termios.TCSADRAIN, old)
            except Exception:
                pass
        os.close(fd)

summary = {}

def decide(bot_id, label, module_name, default_url, explicit_url, url_forced):
    global MODULE_STATES
    existing = None
    for b in existing_bots:
        if isinstance(b, dict) and b.get("id") == bot_id:
            existing = b
            break
    if existing is not None and str(existing.get("protocol") or "satori") not in ("", "satori"):
        summary[bot_id] = {"enabled": bool(existing.get("enabled")), "state": "custom_skipped"}
        print(f"  配置里已有同名的非 Satori 连接 {bot_id}，已原样保留不动。")
        return None

    existing_url = str((existing or {}).get("url") or "").strip().rstrip("/")
    old_tok = ""
    if existing and isinstance(existing.get("token"), str):
        t = existing["token"].strip()
        if t and t != "********":
            old_tok = t
    url_forced = bool(url_forced)
    explicit = str(explicit_url or "").strip().rstrip("/")
    custom_url = ""
    if url_forced:
        custom_url = explicit or default_url
    elif existing_url and existing_url != default_url and "://" in existing_url:
        custom_url = existing_url

    # 自定义地址：沿用只读探测 + 可选口令输入，保持完全可控。
    if custom_url:
        url = custom_url
        res = probe(url, old_tok)
        enabled = False
        tok = old_tok
        state = "offline"
        disp = clean_display_url(url)
        if res == "OK":
            enabled = True
            state = "online"
            print(f"  已检测到{label}在线（{disp}），已自动为你接入并启用。")
        elif res in ("AUTH", "BADTOKEN"):
            state = "need_token"
            if interactive:
                entered = ask_token_no_echo(label)
                if entered:
                    r2 = probe(url, entered)
                    if r2 == "OK":
                        tok = entered
                        enabled = True
                        state = "online"
                        print(f"  口令验证通过，{label}已接入并启用。")
                    else:
                        tok = entered
                        enabled = False
                        print(f"  输入的口令暂未通过{module_name}验证；口令已只保存在本地权限 0600 的配置里，连接先保持停用。核对口令后可到知微控制台修改并启用。")
                else:
                    print(f"  {label}需要口令（token）验证，已跳过输入并写好「未启用」配置。之后可在知微控制台填入 token 启用，或重跑本安装脚本。")
            else:
                enabled = False
                if res == "BADTOKEN" and old_tok:
                    print(f"  {label}没通过本地已保存口令的校验，已先保持该连接停用（原 token 保留不删除）。核对后在知微控制台启用即可。")
                else:
                    print(f"  {label}开启了口令（token）验证：已把配置写好但保持「未启用」，不会卡住安装。拿到模块 token 后在知微控制台填入并启用即可。")
        else:
            state = "offline"
            if existing is not None:
                enabled = bool(existing.get("enabled", False))
                print(f"  暂时没连上{label}（{disp}，模块可能未开启）。已保留你原有的连接设置（启用={'是' if enabled else '否'}）。")
            else:
                enabled = False
                print(f"  暂未检测到{label}的 Satori 服务（{disp} 未响应）。如果装了「{module_name}」模块，请先在模块里开启 Satori；已为你写好未启用的模板，开好模块后在知微控制台启用或重跑本脚本即可。没装该模块可忽略。")
        summary[bot_id] = {"enabled": enabled, "state": state, "url": disp}
        if existing is not None:
            merged = dict(existing)
            merged.update({"id": bot_id, "protocol": "satori", "url": url, "token": tok, "enabled": bool(enabled)})
            return merged
        return {"id": bot_id, "enabled": bool(enabled), "protocol": "satori", "url": url, "token": tok}

    # 本机模块联动：地址留空，每次连接自动读取模块当前端口与令牌；手填 token 可覆盖。
    if MODULE_STATES is None:
        MODULE_STATES = read_modules()
    st = MODULE_STATES[bot_id]
    spec = MODULES[bot_id]
    port = st.get("port") or spec["default_port"]
    disp = f"http://127.0.0.1:{port}"
    tok = old_tok
    enabled = False
    state = "offline"
    if not st.get("readable"):
        state = "need_root"
        print(f"  {label}已安装，但暂时读不到模块设置：请检查 Termux 的 root 授权（或在控制台手动填写地址与令牌）。")
    elif not st.get("installed"):
        state = "offline"
        if existing is not None:
            print(f"  暂未检测到{label}模块（{disp} 未安装）；已保留原连接设置，装好模块后打开对应账号即可自动连接。")
        else:
            print(f"  暂未检测到{label}模块；已写好跟随配置但保持未启用，装好模块后启用即可自动连接。")
    elif st.get("disabled"):
        state = "offline"
        print(f"  {label}已在 root 管理器中关闭；打开模块后启用账号即可自动连接。")
    else:
        enabled = True
        state = "online"
        mod_tok = st.get("token") or ""
        if tok:
            tok = "" if (mod_tok and tok == mod_tok) else tok
        if tok:
            print(f"  已检测到{label}：自动跟随模块端口（{disp}），并保留你手动填写的访问令牌。")
        else:
            print(f"  已检测到{label}：自动跟随模块端口与令牌（{disp}），无需手填。")
    summary[bot_id] = {"enabled": enabled, "state": state, "url": disp}
    if existing is not None:
        merged = dict(existing)
        merged.update({"id": bot_id, "protocol": "satori", "url": "", "token": tok, "enabled": bool(enabled), "module": bot_id})
        return merged
    return {"id": bot_id, "enabled": bool(enabled), "protocol": "satori", "url": "", "token": tok, "module": bot_id}

m_qq = decide("satori_qq", "QQ 模块（知弦 satori-qq）", "知弦 satori-qq", "http://127.0.0.1:3001", qq_url, qq_explicit)
m_wx = decide("satori_wx", "微信模块（知言 satori-wx）", "知言 satori-wx", "http://127.0.0.1:5601", wx_url, wx_explicit)
updates = {}
if m_qq is not None:
    updates["satori_qq"] = m_qq
if m_wx is not None:
    updates["satori_wx"] = m_wx

out_bots = []
seen_ids = set()
for b in existing_bots:
    if isinstance(b, dict) and b.get("id") in updates:
        bid = b["id"]
        if bid not in seen_ids:
            out_bots.append(updates[bid])
            seen_ids.add(bid)
    else:
        out_bots.append(b)
        if isinstance(b, dict) and "id" in b:
            seen_ids.add(b["id"])
for bid in ("satori_qq", "satori_wx"):
    if bid in updates and bid not in seen_ids:
        out_bots.append(updates[bid])
        seen_ids.add(bid)

fd = os.open(bots_out, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
with os.fdopen(fd, "w", encoding="utf-8") as f:
    json.dump(out_bots, f, ensure_ascii=False)
json.dump(summary, open(summary_out, "w", encoding="utf-8"), ensure_ascii=False)
PY
        if [ "$?" -ne 0 ]; then
            fail "Satori 配置合并失败（未改动原配置）。"
        fi
        if [ -s "$tmp/bots.json" ]; then
            BOTS_JSON="$(cat "$tmp/bots.json")"
            if ! host_cli config set bots "$BOTS_JSON" --root "$ROOT" >"$tmp/cfg-bots.out" 2>"$tmp/cfg-bots.err"; then
                tail -n 5 "$tmp/cfg-bots.err" | sed -E 's/([?&]t=)[A-Za-z0-9_-]+/\1<redacted>/g' >&2 || true
                fail "写入 bots 配置未通过宿主校验，自动回滚。"
            fi
        fi
    fi

    chmod 600 "$ROOT/config.toml" 2>/dev/null || true
    if ! host_cli config validate --root "$ROOT" >"$tmp/cfg-validate.out" 2>"$tmp/cfg-validate.err"; then
        tail -n 8 "$tmp/cfg-validate.out" "$tmp/cfg-validate.err" 2>/dev/null | sed -E 's/([?&]t=)[A-Za-z0-9_-]+/\1<redacted>/g' >&2 || true
        fail "宿主与插件配置校验（config validate）未通过，自动回滚。"
    fi
    chmod 600 "$ROOT/config.toml" 2>/dev/null || true
    ok "配置校验通过（config.toml 权限 0600，已有密钥与自定义设置均已保留）"

    # ================= 6/7 常驻服务、命令入口与桌面快捷方式 =================
    step "6/7 正在配置开机自启、保活守护与桌面快捷方式…"

    KEEPER_BASE="${KEEPER_BASE_OVERRIDE:-/data/local/tmp/${SERVICE}-keeper}"
    if [ "$SANDBOX_MODE" = "1" ]; then
        KEEPER_BASE="${KEEPER_BASE_OVERRIDE:-$ROOT/run/keeper}"
    fi

    CTL_FILE="$ROOT/bin/acumen-ctl"
    python3 - "$CTL_FILE" "$ROOT" "$SERVICE" "$SVDIR_DIR" "$PREFIX_DIR" "$KEEPER_BASE" "$HOME_DIR" <<'PY' || fail "生成 acumen-ctl 失败"
import os, shlex, sys
out, root, service, svdir, prefix, kbase, home_dir = sys.argv[1:8]
vals = [
    ("ACUMEN_HOME_BAKED", root),
    ("ACUMEN_SERVICE_BAKED", service),
    ("ACUMEN_SVDIR_BAKED", svdir),
    ("ACUMEN_PREFIX_BAKED", prefix),
    ("ACUMEN_KEEPER_BASE_BAKED", kbase),
    ("ACUMEN_USER_HOME_BAKED", home_dir),
]
lines = ["#!" + os.path.join(prefix, "bin", "sh"), "# acumen-managed-ctl（由 install.sh 安装，专管本实例）"]
for k, v in vals:
    lines.append(k + "=" + shlex.quote(v))
open(out + ".tmp", "w", encoding="utf-8").write("\n".join(lines) + "\n")
PY
    cat >> "$CTL_FILE.tmp" <<'CTL_BODY_EOF'
set -u
ROOT="${ACUMEN_HOME:-$ACUMEN_HOME_BAKED}"
SERVICE="${ACUMEN_SERVICE:-$ACUMEN_SERVICE_BAKED}"
SVDIR="${ACUMEN_SVDIR:-$ACUMEN_SVDIR_BAKED}"
PREFIX="${ACUMEN_TERMUX_PREFIX:-$ACUMEN_PREFIX_BAKED}"
KEEPER_BASE="${ACUMEN_KEEPER_BASE:-$ACUMEN_KEEPER_BASE_BAKED}"
export ACUMEN_HOME="$ROOT" ACUMEN_SERVICE="$SERVICE" ACUMEN_SVDIR="$SVDIR" SVDIR
export PATH="$PREFIX/bin:$PATH"
SVC="$SVDIR/$SERVICE"
SV="$(command -v sv 2>/dev/null || echo "$PREFIX/bin/sv")"
BIN="$ROOT/bin/acumen"
CONSOLE_FILE="$ROOT/state/console-url.txt"
READY_TIMEOUT="${ACUMEN_READY_TIMEOUT:-60}"

say() { printf '%s\n' "$*"; }
ok() { printf '  [OK] %s\n' "$*"; }
warn() { printf '  ! %s\n' "$*" >&2; }
sv_call() { SVDIR="$SVDIR" "$SV" -w "${SV_WAIT:-10}" "$@" </dev/null 9>&- >/dev/null 2>&1; }

host_pid_alive() {
    python3 - "$ROOT" <<'PY'
import os, sys
root = sys.argv[1]
try:
    pid = int(open(os.path.join(root, "run", "host.pid")).read().strip())
except Exception:
    raise SystemExit(1)
if pid <= 1 or not os.path.isdir("/proc/%d" % pid):
    raise SystemExit(1)
try:
    cmd = open("/proc/%d/cmdline" % pid, "rb").read()
except Exception:
    raise SystemExit(1)
raise SystemExit(0 if root.encode() in cmd else 1)
PY
}

host_ready() {
    python3 - "$ROOT" <<'PY'
import json, os, sys, urllib.parse, urllib.request
root = sys.argv[1]
try:
    pid = int(open(os.path.join(root, "run", "host.pid")).read().strip())
    if pid <= 1 or not os.path.isdir("/proc/%d" % pid):
        raise SystemExit(1)
    raw = open(os.path.join(root, "state", "console-url.txt"), encoding="utf-8").read().strip().splitlines()[0].strip()
    u = urllib.parse.urlsplit(raw)
    if u.scheme != "http" or (u.hostname or "") not in ("127.0.0.1", "localhost", "::1"):
        raise SystemExit(1)
    token = urllib.parse.parse_qs(u.query).get("t", [""])[0]
    req = urllib.request.Request("http://%s/api/state" % u.netloc, headers={"Cookie": "acumen_token=" + token})
    with urllib.request.urlopen(req, timeout=2) as r:
        d = json.loads(r.read().decode("utf-8"))
    hpid = int((d.get("host") or {}).get("pid") or 0)
    raise SystemExit(0 if hpid == pid and hpid > 1 else 1)
except Exception:
    raise SystemExit(1)
PY
}

wait_ready() {
    local limit="${1:-$READY_TIMEOUT}" i max
    max=$(awk -v l="$limit" 'BEGIN{printf "%d", l*3}')
    i=0
    while [ "$i" -lt "$max" ]; do
        host_ready && return 0
        sleep 0.3
        i=$((i + 1))
    done
    return 1
}

runsvdir_alive() {
    python3 - "$SVDIR" "$PREFIX" <<'PY'
import os, sys
svd, prefix = sys.argv[1], sys.argv[2]
me = os.getpid()
for name in os.listdir("/proc"):
    if not name.isdigit() or int(name) == me:
        continue
    try:
        args = [x.decode("utf-8", "replace") for x in open("/proc/%s/cmdline" % name, "rb").read().split(b"\0") if x]
    except Exception:
        continue
    if args and os.path.basename(args[0]) == "runsvdir" and svd in args[1:]:
        raise SystemExit(0)
if svd == os.path.join(prefix, "var/service"):
    try:
        pid = int(open(os.path.join(prefix, "var/run/service-daemon.pid")).read().strip())
        args = open("/proc/%d/cmdline" % pid, "rb").read().split(b"\0")
        if args and os.path.basename(args[0].decode()) == "runsvdir":
            raise SystemExit(0)
    except SystemExit:
        raise
    except Exception:
        pass
raise SystemExit(1)
PY
}

ensure_runsvdir() {
    mkdir -p -- "$ROOT/logs" "$ROOT/run" 2>/dev/null || true
    if [ "$SVDIR" != "$PREFIX/var/service" ]; then
        if ! runsvdir_alive; then
            local rs="$PREFIX/bin/runsvdir"
            [ -x "$rs" ] || rs="$(command -v runsvdir 2>/dev/null || true)"
            [ -n "$rs" ] || return 2
            ( exec 9>&-; cd "$SVDIR" 2>/dev/null && exec setsid "$rs" "$SVDIR" </dev/null >"$ROOT/logs/runsvdir.log" 2>&1 ) &
            echo $! > "$ROOT/run/runsvdir.pid"
        fi
    else
        if ! runsvdir_alive && command -v service-daemon >/dev/null 2>&1; then
            service-daemon start </dev/null 9>&- >/dev/null 2>&1 || true
        fi
    fi
    local i
    i=0
    while [ "$i" -lt 100 ]; do
        [ -e "$SVC/supervise/ok" ] && return 0
        sleep 0.2
        i=$((i + 1))
    done
    return 2
}

print_log_tail() {
    local file="$ROOT/logs/plugin-host.log"
    [ -f "$file" ] || return 0
    tail -n 15 "$file" 2>/dev/null | sed -E 's/(\?|&)t=[A-Za-z0-9_-]+/\1t=<redacted>/g; s/console ready at [^ ]+/console ready at <redacted-url>/g; s/(token|api_key|secret|password|cookie)([=:])[[:space:]]*[^ ,]+/\1\2<redacted>/Ig'
}

cmd_status() {
    local binver=""
    [ -x "$BIN" ] && binver=$("$BIN" version </dev/null 9>&- 2>/dev/null | awk '{print $NF}')
    python3 - "$ROOT" "$SERVICE" "$SVC" "$SV" "$KEEPER_BASE" "$binver" "$CONSOLE_FILE" <<'PY'
import json, os, subprocess, sys, time, urllib.parse, urllib.request
root, service, svc, svbin, kbase, binver, cfile = sys.argv[1:8]
try:
    st = subprocess.run([svbin, "status", svc], capture_output=True, text=True, timeout=5, env=dict(os.environ, SVDIR=os.path.dirname(svc))).stdout.strip()
except Exception:
    st = ""
state = None
try:
    raw = open(cfile, encoding="utf-8").read().strip()
    u = urllib.parse.urlsplit(raw)
    t = urllib.parse.parse_qs(u.query).get("t", [""])[0]
    if u.scheme == "http" and (u.hostname or "") in ("127.0.0.1", "localhost", "::1"):
        req = urllib.request.Request("http://%s/api/state" % u.netloc, headers={"Cookie": "acumen_token=" + t})
        with urllib.request.urlopen(req, timeout=3) as r:
            state = json.loads(r.read().decode("utf-8"))
except Exception:
    state = None
ver = (state or {}).get("host", {}).get("version") or binver or "?"
print("知微 v%s · 实例 %s" % (ver, root))
if state is not None:
    h = state.get("host") or {}
    conns = (state.get("satori") or {}).get("connections") or []
    online = sum(1 for c in conns if c.get("online") and c.get("events_live"))
    plugins = state.get("plugins") or []
    enabled_features = sum(1 for p in plugins for f in (p.get("features") or []) if f.get("enabled"))
    print("  状态：运行中 · PID %s · 已运行 %s 秒" % (h.get("pid"), int(h.get("uptime_seconds", 0))))
    print("  Satori 连接：%d/%d 在线" % (online, len(conns)))
    for c in conns:
        mark = "在线" if (c.get("online") and c.get("events_live")) else "未连接"
        print("    - %s（%s/%s）：%s" % (c.get("login_id"), c.get("platform"), c.get("adapter"), mark))
    print("  插件：%d 个包 · %d 个功能已启用" % (len(plugins), enabled_features))
    errs = state.get("worker_errors") or []
    if errs:
        print("  健康：有 %d 项 worker 告警（可在控制台「诊断/日志」查看）" % len(errs))
    else:
        print("  健康：worker 检查正常")
    print("  控制台：已就绪（桌面点「acumen-控制台」或命令 acumen-ctl console 一键打开，无需手动复制口令）")
else:
    if os.path.exists(os.path.join(svc, "down")):
        print("  状态：已停止（保留手动停止标记，守护不会自动拉起；用「acumen-启动」启动）")
    else:
        print("  状态：当前未在运行或正在启动（%s）" % (st or "无 sv 输出"))
try:
    kv = dict(line.split("=", 1) for line in open(kbase + ".status").read().splitlines() if "=" in line)
    age = int(time.time()) - int(float(kv.get("ts", "0")))
    if age <= 300:
        print("  root 守护：在岗（%d 秒前巡检）" % age)
except Exception:
    pass
PY
}

cmd_start() {
    [ -x "$BIN" ] || { warn "找不到宿主程序 $BIN，请先运行安装脚本安装。"; return 1; }
    [ -d "$SVC" ] || { warn "找不到本实例的 runit 服务目录 $SVC（可用 ACUMEN_SERVICE / ACUMEN_HOME 指定，或先运行 install.sh）。"; return 1; }
    say "正在启动知微…"
    rm -f -- "$SVC/down" 2>/dev/null || true
    if ensure_runsvdir; then
        sv_call up "$SVC" || true
    else
        warn "runit 监督树暂未就绪，先直接拉起知微进程（重启 Termux 后 runit 自动接管）。"
        ( exec 9>&-; setsid "$SVC/run" </dev/null >>"$ROOT/logs/direct-run.log" 2>&1 ) &
        echo $! > "$ROOT/run/direct.pid"
    fi
    command -v termux-wake-lock >/dev/null 2>&1 && termux-wake-lock >/dev/null 2>&1 || true
    if wait_ready "$READY_TIMEOUT"; then
        ok "知微已启动"
        cmd_status
        say ""
        say "常用方式：桌面快捷方式「acumen-控制台」一键打开网页面板；「acumen-状态」看状态。"
        return 0
    fi
    warn "启动后等待就绪超时，最近日志（已脱敏）："
    print_log_tail >&2
    return 1
}

cmd_stop() {
    if [ ! -d "$SVC" ]; then
        ok "知微未在运行（服务目录不存在）。"
        return 0
    fi
    touch "$SVC/down" 2>/dev/null || true
    if [ -e "$SVC/supervise/ok" ]; then
        sv_call down "$SVC" || true
    fi
    local hp i
    hp=$(cat "$ROOT/run/host.pid" 2>/dev/null || true)
    case "$hp" in ''|*[!0-9]*) hp="" ;; esac
    if [ -n "$hp" ] && [ "$hp" -gt 1 ] && [ -d "/proc/$hp" ]; then
        if tr '\0' ' ' < "/proc/$hp/cmdline" 2>/dev/null | grep -F -- "$ROOT" >/dev/null 2>&1; then
            kill -TERM "$hp" 2>/dev/null || true
        fi
    fi
    i=0
    while [ "$i" -lt 100 ]; do
        host_pid_alive || break
        sleep 0.2
        i=$((i + 1))
    done
    command -v termux-wake-unlock >/dev/null 2>&1 && termux-wake-unlock >/dev/null 2>&1 || true
    ok "知微已停止。已留下停止标记，开机守护不会偷偷把它拉起来；想用时点「acumen-启动」即可。"
    return 0
}

cmd_restart() {
    [ -x "$BIN" ] || { warn "找不到宿主程序 $BIN，请先安装。"; return 1; }
    [ -d "$SVC" ] || { warn "找不到服务目录 $SVC，请先运行 install.sh。"; return 1; }
    say "正在重启知微…"
    if [ -e "$SVC/down" ] || [ ! -e "$SVC/supervise/ok" ]; then
        cmd_start
        return $?
    fi
    rm -f -- "$SVC/down" 2>/dev/null || true
    ensure_runsvdir >/dev/null 2>&1 || true
    if ! sv_call restart "$SVC"; then
        sv_call up "$SVC" || true
    fi
    command -v termux-wake-lock >/dev/null 2>&1 && termux-wake-lock >/dev/null 2>&1 || true
    if wait_ready "$READY_TIMEOUT"; then
        ok "知微已重启"
        cmd_status
        return 0
    fi
    warn "重启后等待控制台就绪超时，尝试完整停止后重新拉起…"
    cmd_stop >/dev/null 2>&1 || true
    cmd_start
}

cmd_console() {
    local url=""
    if [ -s "$CONSOLE_FILE" ]; then url=$(head -n 1 "$CONSOLE_FILE" 2>/dev/null || true); fi
    if [ -z "$url" ] && [ -d "$SVC" ] && [ ! -e "$SVC/down" ]; then
        say "控制台还没就绪，正在帮你启动知微…"
        if cmd_start >/dev/null 2>&1; then
            url=$(head -n 1 "$CONSOLE_FILE" 2>/dev/null || true)
        fi
    fi
    if [ -z "$url" ]; then
        warn "控制台地址还没生成（知微可能还没启动）。请先运行「acumen-启动」或 acumen-ctl start。"
        return 1
    fi
    local opener="${ACUMEN_CONSOLE_OPENER:-termux-open-url}"
    if command -v "$opener" >/dev/null 2>&1 || [ -x "$opener" ]; then
        if "$opener" "$url" </dev/null 9>&- >/dev/null 2>&1; then
            ok "已在浏览器打开知微控制台。"
            say "  （带口令的本机地址保存在 $CONSOLE_FILE，含登录凭据请勿转发给别人）"
            return 0
        fi
    fi
    say "当前环境没能直接拉起浏览器。控制台地址（含登录口令，请勿外传）保存在："
    say "  $CONSOLE_FILE"
    say "  可用这条命令查看后复制到浏览器地址栏打开：cat \"$CONSOLE_FILE\""
    return 0
}

cmd_open() { cmd_status; say ""; cmd_console; }

cmd_logs() {
    local name="host" follow=0 a file=""
    for a in "$@"; do
        case "$a" in -f|--follow) follow=1 ;; *) name="$a" ;; esac
    done
    case "$name" in ''|*[!A-Za-z0-9_-]*) warn "功能名只能含字母数字下划线横线"; return 2 ;; esac
    file="$ROOT/logs/plugin-$name.log"
    if [ ! -f "$file" ]; then
        file=$(ls -1t "$ROOT/logs/runit/" 2>/dev/null | grep -v '^config$' | head -n 1 || true)
        [ -n "$file" ] && file="$ROOT/logs/runit/$file"
    fi
    if [ -z "$file" ] || [ ! -f "$file" ]; then
        warn "找不到日志文件（目录：$ROOT/logs）。"
        return 1
    fi
    local filter='s/(\?|&)t=[A-Za-z0-9_-]+/\1t=<redacted>/g; s/console ready at [^ ]+/console ready at <redacted-url>/g; s/(token|api_key|apikey|secret|password|cookie)([=:])[[:space:]]*[^ ,]+/\1\2<redacted>/Ig'
    if [ "$follow" = "1" ]; then
        tail -n 60 -F "$file" 2>/dev/null | while IFS= read -r line; do printf '%s\n' "$line" | sed -E "$filter"; done
    else
        tail -n 80 "$file" 2>/dev/null | sed -E "$filter"
    fi
}

cmd_doctor() {
    [ -x "$BIN" ] || { warn "宿主程序不存在：$BIN"; return 1; }
    "$BIN" doctor --root "$ROOT" </dev/null 9>&-
}

cmd_wake() {
    [ -d "$SVC" ] || exit 0
    [ -e "$SVC/down" ] && exit 0
    ensure_runsvdir >/dev/null 2>&1 || true
    command -v termux-wake-lock >/dev/null 2>&1 && termux-wake-lock >/dev/null 2>&1 || true
    [ -e "$SVC/supervise/ok" ] && sv_call up "$SVC" || true
    exit 0
}

cmd_help() {
    cat <<EOF
知微（Acumen）管理命令（实例：$ROOT · 服务：$SERVICE）

在 Termux 里直接输入 acumen 加命令即可，例如 acumen status：
  acumen               看这份命令清单
  acumen start         启动知微并等待就绪
  acumen stop          停止知微（保留停止标记，开机守护不会偷偷拉起）
  acumen restart       重启知微
  acumen status        查看运行状态、QQ/微信连接与保活情况（不打印口令）
  acumen console       一键打开 Web 控制台（口令只在后台传递，不回显）
  acumen open          先看状态再打开控制台
  acumen logs [功能] [-f]  查看日志，自动隐藏口令与 token（-f 持续跟随）
  acumen doctor        输出环境与插件诊断 JSON
  acumen update [check|apply]  检查 / 应用插件在线更新
  acumen config ...    管理 config.toml 配置（统一校验并自动备份）

日常最省事：
  · 桌面小组件快捷方式：acumen-启动 / acumen-停止 / acumen-状态 / acumen-控制台 / acumen-帮助
  · 打开 Termux 时会自动唤醒并拉起知微（手动停止后不会自动拉起）
  · 机器人默认自动跟随本机知弦 QQ 与知言微信模块的端口和令牌
EOF
}

case "${0##*/}" in
    acumen-start) set -- start "$@" ;;
    acumen-stop) set -- stop "$@" ;;
    acumen-restart) set -- restart "$@" ;;
    acumen-status) set -- status "$@" ;;
    acumen-console) set -- console "$@" ;;
esac

case "${1:-help}" in
    start|up) cmd_start ;;
    stop|down) cmd_stop ;;
    restart) cmd_restart ;;
    status|s) cmd_status ;;
    console|ui) cmd_console ;;
    open) cmd_open ;;
    logs|log) shift || true; cmd_logs "$@" ;;
    doctor) cmd_doctor ;;
    update)
        sub="${2:-check}"
        case "$sub" in
            check) "$BIN" update check --root "$ROOT" </dev/null 9>&- ;;
            apply) "$BIN" update apply --root "$ROOT" </dev/null 9>&- ;;
            *) warn "update 只支持 check 或 apply"; exit 2 ;;
        esac
        ;;
    config) shift || true; "$BIN" config --root "$ROOT" "$@" </dev/null 9>&- ;;
    wake) cmd_wake ;;
    version|--version) "$BIN" version </dev/null 9>&- ;;
    help|帮助|-h|--help|?) cmd_help ;;
    *) warn "不认识命令「${1}」"; cmd_help; exit 2 ;;
esac
CTL_BODY_EOF
    mv -f -- "$CTL_FILE.tmp" "$CTL_FILE" && chmod 0755 "$CTL_FILE" || fail "安装 acumen-ctl 失败"
    sh -n "$CTL_FILE" && bash -n "$CTL_FILE" || fail "生成的 acumen-ctl 语法自检未通过"

    # ---- 系统 PATH 下的 acumen 控制入口（只在不存在或本来就是本脚本管理的副本时写入） ----
    mkdir -p -- "$BIN_LINK_DIR" 2>/dev/null || true
    if [ -w "$BIN_LINK_DIR" ]; then
        CLI_SHIM="$BIN_LINK_DIR/acumen"
        write_shim=0
        if [ ! -e "$CLI_SHIM" ]; then write_shim=1; fi
        if [ -f "$CLI_SHIM" ] && grep -q '^# acumen-managed-shim' "$CLI_SHIM" 2>/dev/null; then write_shim=1; fi
        if [ "$write_shim" = "1" ]; then
            {
                printf '#!%s\n' "$PREFIX_DIR/bin/sh"
                printf '# acumen-managed-shim\n'
                printf 'export ACUMEN_HOME="${ACUMEN_HOME:-%s}"\n' "$(shq "$ROOT")"
                printf 'export ACUMEN_SERVICE=%s\n' "$(shq "$SERVICE")"
                printf 'export ACUMEN_SVDIR=%s\n' "$(shq "$SVDIR_DIR")"
                printf 'export PATH="%s:${PATH:-/system/bin:/usr/bin}"\n' "$(shq "$PREFIX_DIR/bin")"
                printf 'exec %s "$@"\n' "$(shq "$CTL_FILE")"
            } > "$CLI_SHIM.tmp.$$"
            chmod 0755 "$CLI_SHIM.tmp.$$" && mv -f -- "$CLI_SHIM.tmp.$$" "$CLI_SHIM"
            ok "命令行入口已就绪：在 Termux 里直接输入 acumen start|stop|status|console 即可"
        else
            say "  提示：$CLI_SHIM 已被其它知微实例占用，已为你保留未覆盖；本实例可用快捷方式或 $CTL_FILE 管理。"
        fi
    fi

    # ---- runit 服务目录（run / finish / log/run） ----
    if [ "$NO_SERVICE" != "1" ]; then
        mkdir -p -- "$SVC/log" "$ROOT/logs/runit" || fail "创建 runit 服务目录失败"
        chmod 755 "$SVC" "$SVC/log" 2>/dev/null || true
        chmod 700 "$ROOT/logs/runit" 2>/dev/null || true
        printf 's1048576\nn5\n' > "$ROOT/logs/runit/config"
        chmod 600 "$ROOT/logs/runit/config" 2>/dev/null || true
        python3 - "$SVC" "$ROOT" "$SERVICE" "$SVDIR_DIR" "$PREFIX_DIR" "$HOME_DIR" "$CTL_FILE" <<'PY' || fail "生成 runit run 脚本失败"
import os, shlex, sys
svc, root, service, svdir, prefix, home_dir, ctl = sys.argv[1:8]
q = shlex.quote
sh_bin = os.path.join(prefix, "bin", "sh")
if not os.path.exists(sh_bin):
    sh_bin = "/bin/sh"

envs = [
    ("HOME", home_dir),
    ("PATH", prefix + "/bin:" + prefix + "/local/bin:/system/bin:/system/xbin"),
    ("LD_LIBRARY_PATH", prefix + "/lib"),
    ("ACUMEN_HOME", root),
    ("ACUMEN2_HOME", root),
    ("ACUMEN_SERVICE", service),
    ("ACUMEN_SVDIR", svdir),
    ("SVDIR", svdir),
    ("NO_PROXY", "127.0.0.1,localhost,::1"),
    ("no_proxy", "127.0.0.1,localhost,::1"),
    ("ACUMEN_POWER_RESTART_CMD", q(ctl) + " restart"),
    ("ACUMEN_POWER_STOP_CMD", q(ctl) + " stop"),
]
run_lines = ["#!" + sh_bin, "umask 077"]
cert = os.path.join(prefix, "etc/tls/cert.pem")
if os.path.isfile(cert):
    envs.append(("SSL_CERT_FILE", cert))
for k, v in envs:
    run_lines.append("export " + k + "=" + q(v))
ldso = os.path.join(prefix, "lib", "libtermux-exec-ld-preload.so")
if not os.path.isfile(ldso):
    alt = os.path.join(prefix, "lib", "libtermux-exec.so")
    if os.path.isfile(alt):
        ldso = alt
if os.path.isfile(ldso):
    run_lines.append("export LD_PRELOAD=" + q(ldso))
run_lines += [
    "mkdir -p " + q(os.path.join(root, "logs/runit")) + " " + q(os.path.join(root, "run")),
    "date +%s > " + q(os.path.join(root, "run/runit.started")) + " 2>/dev/null || true",
    "if command -v termux-wake-lock >/dev/null 2>&1; then termux-wake-lock >/dev/null 2>&1 || true; fi",
    "exec " + q(os.path.join(root, "bin/acumen")) + " serve --root " + q(root),
]
open(os.path.join(svc, "run.new"), "w", encoding="utf-8").write("\n".join(run_lines) + "\n")
os.chmod(os.path.join(svc, "run.new"), 0o755)
os.replace(os.path.join(svc, "run.new"), os.path.join(svc, "run"))

finish_lines = [
    "#!" + sh_bin,
    'code="${1:-0}"',
    'case "$code" in 0|-1|111) exit 0 ;; esac',
    'now=$(date +%s 2>/dev/null || echo 0)',
    "started=$(cat " + q(os.path.join(root, "run/runit.started")) + " 2>/dev/null || echo 0)",
    'case "$started" in ""|*[!0-9]*) started=0 ;; esac',
    'elapsed=$((now - started))',
    'if [ "$elapsed" -ge 0 ] && [ "$elapsed" -lt 15 ]; then sleep 5; fi',
    'exit 0',
]
open(os.path.join(svc, "finish.new"), "w", encoding="utf-8").write("\n".join(finish_lines) + "\n")
os.chmod(os.path.join(svc, "finish.new"), 0o755)
os.replace(os.path.join(svc, "finish.new"), os.path.join(svc, "finish"))

svlogd = os.path.join(prefix, "bin", "svlogd")
runit_log_dir = os.path.join(root, "logs", "runit")
log_run = [
    "#!" + sh_bin,
    "umask 077",
    "mkdir -p " + q(runit_log_dir),
    "chmod 700 " + q(runit_log_dir) + " 2>/dev/null || true",
]
if os.path.isfile(svlogd):
    log_run.append("exec " + q(svlogd) + " -tt " + q(runit_log_dir))
else:
    log_run += ["exec >>" + q(os.path.join(root, "logs/runit-fallback.log")) + " 2>&1", "cat"]
os.makedirs(os.path.join(svc, "log"), exist_ok=True)
open(os.path.join(svc, "log", "run.new"), "w", encoding="utf-8").write("\n".join(log_run) + "\n")
os.chmod(os.path.join(svc, "log", "run.new"), 0o755)
os.replace(os.path.join(svc, "log", "run.new"), os.path.join(svc, "log", "run"))
PY
        sh -n "$SVC/run" && sh -n "$SVC/finish" && sh -n "$SVC/log/run" || fail "runit 脚本语法检查失败"
        ok "runit 服务已配置：$SVC（服务名 $SERVICE）"
    fi

    # ---- 桌面快捷方式（5 个核心中文名 + 兼容既有桌面小组件的名字） ----
    mkdir -p -- "$SHORTCUTS_DIR" 2>/dev/null || warn "无法创建快捷方式目录 $SHORTCUTS_DIR"
    write_shortcut() {
        local name="$1" sub="$2" dst="$SHORTCUTS_DIR/$1"
        {
            printf '#!%s\n' "$PREFIX_DIR/bin/sh"
            printf '# 知微桌面快捷方式：%s（由 install.sh 生成）\n' "$name"
            printf 'export ACUMEN_HOME="${ACUMEN_HOME:-%s}"\n' "$(shq "$ROOT")"
            printf 'export ACUMEN_SERVICE="${ACUMEN_SERVICE:-%s}"\n' "$(shq "$SERVICE")"
            printf 'export ACUMEN_SVDIR="${ACUMEN_SVDIR:-%s}"\n' "$(shq "$SVDIR_DIR")"
            printf 'export PATH="%s:${PATH:-/system/bin:/usr/bin}"\n' "$(shq "$PREFIX_DIR/bin")"
            printf 'exec "${ACUMEN_HOME}/bin/acumen-ctl" %s "$@"\n' "$(shq "$sub")"
        } > "$dst.tmp.$$"
        chmod 0755 "$dst.tmp.$$" && mv -f -- "$dst.tmp.$$" "$dst"
    }
    write_shortcut "acumen-启动" start
    write_shortcut "acumen-停止" stop
    write_shortcut "acumen-重启" restart
    write_shortcut "acumen-状态" status
    write_shortcut "acumen-控制台" console
    write_shortcut "acumen-打开控制台" console
    write_shortcut "acumen-状态并打开" open
    write_shortcut "acumen-日志" logs
    write_shortcut "acumen-doctor" doctor
    write_shortcut "acumen-检查更新" update
    write_shortcut "acumen-帮助" help
    ok "桌面快捷方式已写入 $SHORTCUTS_DIR（启动 / 停止 / 重启 / 状态 / 控制台 / 帮助）"

    # ---- 开机启动（Termux:Boot）与外部快捷方式权限 ----
    if [ "$NO_SERVICE" != "1" ]; then
        mkdir -p -- "$BOOT_DIR" 2>/dev/null || true
        BOOT_NAME="acumen"
        if [ "$SERVICE" != "acumen" ]; then BOOT_NAME="acumen-$SERVICE"; fi
        BOOT_FILE="$BOOT_DIR/$BOOT_NAME"
        {
            printf '#!%s\n' "$PREFIX_DIR/bin/sh"
            printf '# 知微 Termux:Boot 开机自启脚本（由 install.sh 生成）\n'
            printf 'export PATH="%s:${PATH:-/system/bin:/usr/bin}"\n' "$(shq "$PREFIX_DIR/bin")"
            printf 'export ACUMEN_HOME=%s\n' "$(shq "$ROOT")"
            printf 'export ACUMEN_SERVICE=%s\n' "$(shq "$SERVICE")"
            printf 'export ACUMEN_SVDIR=%s\n' "$(shq "$SVDIR_DIR")"
            printf 'command -v termux-wake-lock >/dev/null 2>&1 && termux-wake-lock >/dev/null 2>&1 || true\n'
            printf 'exec %s wake\n' "$(shq "$CTL_FILE")"
        } > "$BOOT_FILE.tmp.$$"
        chmod 0755 "$BOOT_FILE.tmp.$$" && mv -f -- "$BOOT_FILE.tmp.$$" "$BOOT_FILE"
        sh -n "$BOOT_FILE" || fail "Termux:Boot 脚本语法检查失败"

        python3 - "$TERMUX_PROPERTIES" <<'PY' || true
import os, sys
p = sys.argv[1]
os.makedirs(os.path.dirname(p), exist_ok=True)
lines = []
if os.path.exists(p):
    try:
        lines = open(p, encoding="utf-8").read().splitlines()
    except Exception:
        lines = []
out = []
found = False
for line in lines:
    s = line.strip()
    if s.startswith("#") and "allow-external-apps" in s:
        out.append("allow-external-apps = true")
        found = True
    elif s.startswith("allow-external-apps"):
        out.append("allow-external-apps = true")
        found = True
    else:
        out.append(line)
if not found:
    out.append("allow-external-apps = true")
tmp_p = p + ".tmp"
with open(tmp_p, "w", encoding="utf-8") as f:
    f.write("\n".join(out) + "\n")
os.chmod(tmp_p, 0o600)
os.replace(tmp_p, p)
PY
        if [ "$SANDBOX_MODE" != "1" ] && [ -z "$TERMUX_PROPERTIES_OVERRIDE" ]; then
            command -v termux-reload-settings >/dev/null 2>&1 && termux-reload-settings >/dev/null 2>&1 || true
        fi
        # 打开 Termux 时自动唤醒并拉起服务（尊重手动停止的 down 标记）
        python3 - "$BASHRC_FILE" "$CTL_FILE" <<'PY' || true
import os, sys
path, ctl = sys.argv[1], sys.argv[2]
try:
    os.makedirs(os.path.dirname(path), exist_ok=True)
    text = open(path, encoding="utf-8").read() if os.path.exists(path) else ""
except Exception:
    text = ""
begin = "# >>> acumen-autostart >>>"
end = "# <<< acumen-autostart <<<"
lines = text.splitlines()
kept = []
skip = False
for line in lines:
    if line.strip() == begin:
        skip = True
        continue
    if line.strip() == end:
        skip = False
        continue
    if not skip:
        kept.append(line)
while kept and not kept[-1].strip():
    kept.pop()
block = [
    begin,
    "if [ -t 0 ] && [ -x " + "'" + ctl.replace("'", "'\\''") + "'" + " ]; then",
    "  " + "'" + ctl.replace("'", "'\\''") + "'" + " wake >/dev/null 2>&1 || true",
    "fi",
    end,
]
out = "\n".join(kept + ([""] if kept else []) + block) + "\n"
tmp = path + ".tmp"
with open(tmp, "w", encoding="utf-8") as fp:
    fp.write(out)
os.chmod(tmp, 0o600)
os.replace(tmp, path)
PY
    fi

    # ---- root 开机守护脚本（内嵌与仓库 scripts/keeper.sh 逐字节一致的模板） ----
    # >>> ACUMEN_KEEPER_TEMPLATE
    cat > "$tmp/keeper-template.sh" <<'ACUMEN_KEEPER_SH_EOF'
#!/system/bin/sh
# 知微（Acumen）root 开机与保活守护（V3 干净版）：
# 分工：宿主进程崩溃由 runit 拉起；本守护只管开机后以及 Termux 整个应用被系统清理后的恢复，
# 并定期补齐省电白名单与唤醒锁。尊重用户手动停止（服务目录 down 文件）与系统「强行停止」。
# 安装位置默认 /data/adb/service.d/acumen.sh（也可由 install.sh 按 --service 写入 <服务名>.sh）。
# 手动用法：sh acumen.sh [start|restart|stop|status]
# 环境变量（install.sh 安装时会把对应实例的值写进脚本头部）：
#   ACUMEN_HOME      实例根目录（默认 /data/data/com.termux/files/home/acumen）
#   ACUMEN_SERVICE   runit 服务名（默认 acumen，可指定 acumen3 兼容既有服务）
#   ACUMEN_SVDIR     runit 服务父目录（默认 PREFIX/var/service）
#   ACUMEN_WAKE_BIN  唤醒时执行的命令（默认优先 ACUMEN_HOME/bin/acumen-ctl，回退 PREFIX/bin/acumen）

PKG=com.termux
P=${ACUMEN_TERMUX_PREFIX:-/data/data/com.termux/files/usr}
ACUMEN_HOME=${ACUMEN_HOME:-/data/data/com.termux/files/home/acumen}
ACUMEN_SERVICE=${ACUMEN_SERVICE:-acumen}
SVDIR=${ACUMEN_SVDIR:-${SVDIR:-$P/var/service}}
SV="$SVDIR/$ACUMEN_SERVICE"
BASE=${ACUMEN_KEEPER_BASE:-/data/local/tmp/${ACUMEN_SERVICE}-keeper}
LOG=$BASE.log
PID=$BASE.pid
STATUS=$BASE.status
INTERVAL=${ACUMEN_KEEPER_INTERVAL:-60}
SKIP_SYSTEM=${ACUMEN_KEEPER_SKIP_SYSTEM:-0}

if [ -n "${ACUMEN_KEEPER_LOCK:-}" ]; then
    LOCK_FILE=$ACUMEN_KEEPER_LOCK
elif [ -w /data/adb ]; then
    LOCK_FILE=/data/adb/${ACUMEN_SERVICE}-keeper.lock
else
    LOCK_FILE=/data/local/tmp/${ACUMEN_SERVICE}-keeper.lock
fi

log() {
    echo "$(date '+%F %T' 2>/dev/null) $*" >> "$LOG" 2>/dev/null
    if [ "$(stat -c %s "$LOG" 2>/dev/null || echo 0)" -gt 262144 ]; then
        tail -n 300 "$LOG" > "$LOG.tmp" 2>/dev/null && mv -f "$LOG.tmp" "$LOG"
    fi
    chmod 0644 "$LOG" 2>/dev/null
}

running() {
    local p cmd path action
    p=$(cat "$PID" 2>/dev/null)
    case $p in ''|*[!0-9]*) return 1 ;; esac
    [ "$p" -gt 1 ] && [ "$p" != "$$" ] || return 1
    {
        IFS= read -r -d '' cmd && IFS= read -r -d '' path && IFS= read -r -d '' action
    } 2>/dev/null < "/proc/$p/cmdline" || return 1
    [ "$path" = "$0" ] && [ "$action" = loop ]
}

unlocked() { [ -x "$P/bin/sh" ]; }

wants_bot() { [ -d "$SV" ] && [ ! -e "$SV/down" ]; }

proc_is_runsvdir() {
    local proc=$1 first arg found=0
    [ -r "$proc/cmdline" ] || return 1
    {
        IFS= read -r -d '' first || return 1
        case ${first##*/} in runsvdir) ;; *) return 1 ;; esac
        while IFS= read -r -d '' arg; do
            if [ "$arg" = "$SVDIR" ]; then found=1; fi
        done
    } 2>/dev/null < "$proc/cmdline"
    [ "$found" = "1" ] && return 0
    [ "$SVDIR" = "$P/var/service" ] && grep -qa runsvdir "$proc/cmdline" 2>/dev/null
}

runsvdir_alive() {
    local pid p
    if [ "$SVDIR" = "$P/var/service" ]; then
        pid=$(cat "$P/var/run/service-daemon.pid" 2>/dev/null)
        case $pid in
            ''|*[!0-9]*) ;;
            *) [ -d "/proc/$pid" ] && grep -qa runsvdir "/proc/$pid/cmdline" 2>/dev/null && return 0 ;;
        esac
    fi
    for p in /proc/[0-9]*; do
        if proc_is_runsvdir "$p"; then
            return 0
        fi
    done
    return 1
}

force_stopped() {
    [ "$SKIP_SYSTEM" = "1" ] && return 1
    dumpsys package "$PKG" 2>/dev/null | grep -q ' stopped=true'
}

wakelock_held() {
    [ "$SKIP_SYSTEM" = "1" ] && return 0
    dumpsys power 2>/dev/null | grep -q "termux:service-wakelock' ACQ="
}

exempt() {
    exempt_ok=0
    [ "$SKIP_SYSTEM" = "1" ] && return 0
    if dumpsys deviceidle whitelist 2>/dev/null | grep -Fq ",$PKG," || { dumpsys deviceidle whitelist "+$PKG" >/dev/null 2>&1 && dumpsys deviceidle whitelist 2>/dev/null | grep -Fq ",$PKG,"; }; then exempt_ok=1; fi
    cmd appops set "$PKG" RUN_ANY_IN_BACKGROUND allow >/dev/null 2>&1
    cmd appops set "$PKG" RUN_IN_BACKGROUND allow >/dev/null 2>&1
    case $(am get-standby-bucket "$PKG" 2>/dev/null) in
        5|10) ;;
        *) am set-standby-bucket "$PKG" active >/dev/null 2>&1 ;;
    esac
    uid=$(stat -c %u "/data/data/$PKG" 2>/dev/null)
    case "$uid" in ''|*[!0-9]*) return ;; esac
    cmd netpolicy list restrict-background-whitelist 2>/dev/null | grep -qw "$uid" || cmd netpolicy add restrict-background-whitelist "$uid" >/dev/null 2>&1
}

wake_in_termux() {
    local wb="${ACUMEN_WAKE_BIN:-}"
    if [ -z "$wb" ]; then
        if [ -x "$ACUMEN_HOME/bin/acumen-ctl" ]; then
            wb="$ACUMEN_HOME/bin/acumen-ctl"
        else
            wb="$P/bin/acumen"
        fi
    fi
    [ -x "$wb" ] || return 0
    [ "$SKIP_SYSTEM" = "1" ] && return 0
    am startservice --user 0 -n "$PKG/com.termux.app.RunCommandService" -a com.termux.RUN_COMMAND --es com.termux.RUN_COMMAND_PATH "$wb" --esa com.termux.RUN_COMMAND_ARGUMENTS wake --ez com.termux.RUN_COMMAND_BACKGROUND true >/dev/null 2>&1
}

revive() {
    log "拉起：$1"
    wake_in_termux
    sleep 15
    runsvdir_alive && return 0
    wants_bot && ! force_stopped || return 1
    if [ "$SKIP_SYSTEM" != "1" ]; then
        am start --user 0 -n "$PKG/com.termux.app.TermuxActivity" >/dev/null 2>&1
    fi
    sleep 10
    wake_in_termux
    sleep 15
    runsvdir_alive
}

write_status() {
    local ts=${EPOCHREALTIME:-}
    [ -n "$ts" ] || ts=$(date +%s)
    {
        echo "ts=${ts%.*}"
        echo "pid=$$"
        echo "service=$ACUMEN_SERVICE"
        echo "runit=$tree"
        echo "wakelock=$held"
        echo "exempt=$exempt_ok"
    } > "$STATUS.tmp" 2>/dev/null && mv -f "$STATUS.tmp" "$STATUS"
    chmod 0644 "$STATUS" 2>/dev/null
}

loop() {
    if [ -x /system/bin/flock ]; then
        ( : >> "$LOCK_FILE" ) 2>/dev/null || LOCK_FILE="/data/local/tmp/${ACUMEN_SERVICE}-keeper.lock"
        if ( : >> "$LOCK_FILE" ) 2>/dev/null; then
            exec 9<>"$LOCK_FILE"
            /system/bin/flock -n 0 <&9 || exit 1
        fi
    elif command -v flock >/dev/null 2>&1; then
        if ( : >> "$LOCK_FILE" ) 2>/dev/null; then
            exec 9<>"$LOCK_FILE"
            flock -n 9 || exit 1
        fi
    fi
    umask 022
    echo $$ > "$PID"
    chmod 0644 "$PID" 2>/dev/null
    until [ "$(getprop sys.boot_completed 2>/dev/null)" = "1" ] && unlocked; do
        if [ "$SKIP_SYSTEM" = "1" ] && unlocked; then break; fi
        sleep 10
    done
    log "守护启动（pid $$，实例 $ACUMEN_HOME，服务 $ACUMEN_SERVICE）"
    fails=0 tick=0 noted=0 exempt_ok=0 tree=0 held=0
    while true; do
        tick=$((tick + 1))
        pause=$INTERVAL
        tree=0 held=0
        runsvdir_alive && tree=1
        if wants_bot; then
            [ $((tick % 10)) = 1 ] && exempt
            if [ "$tree" = 0 ]; then
                if force_stopped; then
                    [ "$noted" = 1 ] || log "Termux 被强行停止，不自动拉起"
                    noted=1
                elif revive "监督树不在"; then
                    log "已恢复"
                    tree=1
                else
                    fails=$((fails + 1))
                    pause=$((INTERVAL * fails * fails))
                    [ "$pause" -gt 1800 ] && pause=1800
                    log "没拉起来（第 $fails 次），$pause 秒后再试"
                fi
            fi
            if [ "$tree" = 1 ]; then
                fails=0 noted=0
                if wakelock_held; then
                    held=1
                elif ! force_stopped; then
                    log "唤醒锁掉了，补上"
                    wake_in_termux
                    sleep 2
                    wakelock_held && held=1
                fi
            fi
        fi
        write_status
        sleep "$pause"
    done
}

halt() {
    local p
    p=$(cat "$PID" 2>/dev/null)
    case $p in
        ''|*[!0-9]*) ;;
        *) kill "$p" 2>/dev/null; sleep 1; kill -9 "$p" 2>/dev/null ;;
    esac
    rm -f "$PID" "$STATUS"
}

case "${1:-start}" in
    start)
        running && exit 0
        if command -v setsid >/dev/null 2>&1; then
            setsid /system/bin/sh "$0" loop < /dev/null > /dev/null 2>&1 &
        else
            nohup /system/bin/sh "$0" loop < /dev/null > /dev/null 2>&1 &
        fi
        ;;
    restart)
        halt
        /system/bin/sh "$0" start
        i=0
        until running; do
            i=$((i + 1))
            [ "$i" -lt 20 ] || { echo "守护进程未能启动" >&2; exit 1; }
            sleep 0.25
        done
        ;;
    stop) halt ;;
    status)
        running && echo "守护：在跑（pid $(cat "$PID")）" || echo "守护：没在跑"
        cat "$STATUS" 2>/dev/null || true
        tail -n 5 "$LOG" 2>/dev/null || true
        exit 0
        ;;
    loop) loop ;;
    *) echo "用法：$0 [start|restart|stop|status]" >&2; exit 2 ;;
esac
ACUMEN_KEEPER_SH_EOF
    # <<< ACUMEN_KEEPER_TEMPLATE

    KEEPER_MODE="none"
    KEEPER_TARGET="$SERVICE_D_DIR/$SERVICE.sh"
    if [ "$SKIP_ROOT" != "1" ] && [ "$NO_SERVICE" != "1" ]; then
        if [ -n "$SANDBOX_BASE" ] || [ -n "$SERVICE_D_DIR_OVERRIDE" ]; then
            KEEPER_MODE="local"
        elif [ "${EUID:-$(id -u)}" -eq 0 ]; then
            KEEPER_MODE="local_root"
        elif command -v su >/dev/null 2>&1; then
            local_su_uid=$(timeout 8 su -c id -u </dev/null 9>&- 2>/dev/null | tr -d '\r\n ' || true)
            if [ "$local_su_uid" = "0" ]; then KEEPER_MODE="su"; fi
        fi
    fi

    if [ "$KEEPER_MODE" != "none" ]; then
        {
            printf '#!/system/bin/sh\n'
            printf '# 由 install.sh 为实例 %s（服务 %s）安装；内部引用知微 scripts/keeper.sh\n' "$ROOT" "$SERVICE"
            printf 'export ACUMEN_HOME=%s\n' "$(shq "$ROOT")"
            printf 'export ACUMEN_SERVICE=%s\n' "$(shq "$SERVICE")"
            printf 'export ACUMEN_SVDIR=%s\n' "$(shq "$SVDIR_DIR")"
            printf 'export ACUMEN_TERMUX_PREFIX=%s\n' "$(shq "$PREFIX_DIR")"
            printf 'export ACUMEN_WAKE_BIN=%s\n' "$(shq "$CTL_FILE")"
            if [ "$SANDBOX_MODE" = "1" ]; then
                printf 'export ACUMEN_KEEPER_BASE=%s\n' "$(shq "$ROOT/run/keeper")"
                printf 'export ACUMEN_KEEPER_SKIP_SYSTEM=1\n'
                printf 'export ACUMEN_KEEPER_LOCK=%s\n' "$(shq "$ROOT/run/keeper.lock")"
            fi
            tail -n +2 "$tmp/keeper-template.sh"
        } > "$tmp/keeper-built.sh"
        sh -n "$tmp/keeper-built.sh" && bash -n "$tmp/keeper-built.sh" || fail "root 守护脚本语法检查失败"

        if [ "$KEEPER_MODE" = "local" ] || [ "$KEEPER_MODE" = "local_root" ]; then
            mkdir -p -- "$SERVICE_D_DIR" || warn "无法创建守护脚本目录 $SERVICE_D_DIR"
            local_kt="$SERVICE_D_DIR/.acumen-keeper.$$.tmp"
            if cp -- "$tmp/keeper-built.sh" "$local_kt" && chmod 0755 "$local_kt" && mv -f -- "$local_kt" "$KEEPER_TARGET"; then
                chmod 0755 "$KEEPER_TARGET" || true
                if [ "$SANDBOX_MODE" != "1" ] && [ "$NO_START" != "1" ]; then
                    sh "$KEEPER_TARGET" start >/dev/null 2>&1 || warn "开机守护已写入，本次自动启动未完成（重启手机后自动运行）。"
                fi
                ok "root 开机守护已安装：$KEEPER_TARGET"
            else
                warn "写入 root 守护脚本失败，回退到 Termux:Boot 方案。"
                KEEPER_MODE="none"
            fi
        else
            remote_tmp="/data/adb/.acumen-keeper.$$.tmp"
            if su -c "cat > '$remote_tmp'" < "$tmp/keeper-built.sh" 9>&- && \
               timeout 20 su -c "sh -n '$remote_tmp' && chmod 0755 '$remote_tmp' && mv -f '$remote_tmp' '$KEEPER_TARGET'" </dev/null 9>&-; then
                if [ "$NO_START" != "1" ]; then
                    timeout 20 su -c "sh '$KEEPER_TARGET' start" </dev/null 9>&- >/dev/null 2>&1 || warn "开机守护已装好，本次启动命令未确认成功（重启手机后自动生效）。"
                fi
                ok "root 开机守护已安装并生效：$KEEPER_TARGET"
            else
                warn "root 守护写入系统目录没成功（已保留 Termux:Boot 开机脚本作为替代方案）。"
                KEEPER_MODE="none"
            fi
        fi

        if [ "$SANDBOX_MODE" != "1" ]; then
            if [ "$KEEPER_MODE" = "su" ]; then
                timeout 10 su -c "dumpsys deviceidle whitelist +com.termux" </dev/null 9>&- >/dev/null 2>&1 || true
            elif [ "$KEEPER_MODE" = "local_root" ]; then
                dumpsys deviceidle whitelist +com.termux >/dev/null 2>&1 || true
            fi
        fi
    fi

    if [ "$SANDBOX_MODE" != "1" ]; then
        command -v termux-wake-lock >/dev/null 2>&1 && termux-wake-lock >/dev/null 2>&1 || true
    fi

    # ================= 7/7 启动与自检 =================
    step "7/7 正在启动知微并做健康自检…"
    SUPERVISION_MODE="none"
    if [ "$NO_SERVICE" = "1" ]; then
        say "  按参数 --no-service 不启动 runit 服务，执行离线自检…"
    elif [ "$NO_START" = "1" ]; then
        say "  按参数 --no-start 安装后不启动服务，执行离线自检…"
    else
        if [ "$NO_SERVICE" != "1" ]; then
            rm -f -- "$SVC/down" 2>/dev/null || true
            if ensure_supervision; then
                SUPERVISION_MODE="runit"
                sv_call up "$SVC" || true
            else
                SUPERVISION_MODE="direct-fallback"
                start_direct_fallback
            fi
            printf '%s\n' "$SUPERVISION_MODE" > "$ROOT/state/service-mode" 2>/dev/null || true
        fi
    fi

    selfcheck_ok=0
    if [ "$SUPERVISION_MODE" = "none" ]; then
        if host_cli doctor --root "$ROOT" >"$tmp/doctor.json" 2>"$tmp/doctor.err" && host_cli config validate --root "$ROOT" >"$tmp/cfg-v2.out" 2>&1; then
            if python3 -c 'import json,sys; raise SystemExit(0 if json.load(open(sys.argv[1])).get("ok") is True else 1)' "$tmp/doctor.json"; then
                selfcheck_ok=1
            fi
        fi
        if [ "$selfcheck_ok" != "1" ]; then
            fail "离线自检（doctor / config validate）未通过，自动回滚。"
        fi
        ok "离线自检通过（doctor ok，config validate ok）"
    else
        ready_now=0
        for ((i = 0; i < READY_TIMEOUT * 2; i++)); do
            if host_ready; then ready_now=1; break; fi
            sleep 0.5
        done
        if [ "$ready_now" != "1" ]; then
            warn "等待控制台就绪超过 $READY_TIMEOUT 秒。最近脱敏日志："
            tail -n 15 "$ROOT/logs/plugin-host.log" 2>/dev/null | sed -E 's/(\?|&)t=[A-Za-z0-9_-]+/\1t=<redacted>/g; s/console ready at [^ ]+/console ready at <redacted-url>/g' >&2 || true
            fail "启动后控制台自检超时，立即自动回滚到安装前版本。"
        fi
        if ! host_cli doctor --root "$ROOT" >"$tmp/doctor.json" 2>"$tmp/doctor.err"; then
            fail "自检 acumen doctor 返回异常，自动回滚。"
        fi
        if ! python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); raise SystemExit(0 if d.get("ok") is True else 1)' "$tmp/doctor.json"; then
            fail "自检 doctor 报告 ok=false（插件 ELF 或依赖检查未过），自动回滚。"
        fi
        if ! host_cli config validate --root "$ROOT" >"$tmp/cfg-v2.out" 2>"$tmp/cfg-v2.err"; then
            fail "启动后 config validate 未通过，自动回滚。"
        fi
        chmod 600 "$ROOT/config.toml" 2>/dev/null || true
        selfcheck_ok=1
        ok "运行自检通过：控制台已就绪、doctor ok、config validate ok"
    fi

    if [ "$SUPERVISION_MODE" != "none" ]; then
        python3 - "$ROOT" <<'PY' || true
import json, os, sys, urllib.parse, urllib.request
root = sys.argv[1]
try:
    raw = open(os.path.join(root, "state", "console-url.txt"), encoding="utf-8").read().strip()
    u = urllib.parse.urlsplit(raw)
    t = urllib.parse.parse_qs(u.query).get("t", [""])[0]
    req = urllib.request.Request("http://%s/api/state" % u.netloc, headers={"Cookie": "acumen_token=" + t})
    with urllib.request.urlopen(req, timeout=3) as r:
        d = json.loads(r.read().decode("utf-8"))
    conns = (d.get("satori") or {}).get("connections") or []
    online = [c for c in conns if c.get("online") and c.get("events_live")]
    if conns:
        print("  Satori 连接状态：%d/%d 已连上模块" % (len(online), len(conns)))
        for c in conns:
            mark = "在线正常" if (c.get("online") and c.get("events_live")) else "暂未连上模块"
            print("    - %s（%s/%s）：%s" % (c.get("login_id"), c.get("platform"), mark))
    else:
        print("  Satori 连接状态：当前没有已启用的连接（可在下方按提示接入 QQ/微信模块）")
    if conns and len(online) < len(conns):
        print("  小提示：显示「暂未连上模块」多半是 QQ/微信模块还没打开 Satori 或正在启动；知微本体已正常运行，模块开好后会自动重连。")
except Exception:
    pass
PY
    fi

    if [ -s "$tmp/satori-summary.json" ]; then
        python3 - "$tmp/satori-summary.json" <<'PY' || true
import json, sys
s = json.load(open(sys.argv[1], encoding="utf-8"))
for bid, label in (("satori_qq", "QQ（知弦 satori-qq）"), ("satori_wx", "微信（知言 satori-wx）")):
    v = s.get(bid)
    if not v:
        continue
    st = v.get("state")
    if st == "need_token":
        print(f"  待补 token：{label} 模块要求口令验证，token 填好前连接不会启用（也不会影响其它功能）。")
    elif st == "need_root":
        print(f"  待授权：{label} 已安装，但暂时读不到模块设置，请在 KernelSU / Magisk 里给 Termux 授予 root 权限。")
    elif st == "offline":
        print(f"  待开模块：{label} 暂未检测到可用模块，装好并打开模块后在控制台启用账号即可自动连接。")
PY
    fi

    if [ "$V1_ACTIVE" = "1" ]; then
        step "正在清理旧版 1.x 残留（按要求不保留旧版备份）…"
        if [ -n "$ROOT" ]; then
            purge_tree "$ROOT/migration" 2>/dev/null || true
            purge_tree "$ROOT/backups" 2>/dev/null || true
            purge_tree "$ROOT/data/legacy" 2>/dev/null || true
            rm -f -- "$ROOT/state/migration.json" "$ROOT/state/migration2.json" 2>/dev/null || true
        fi
        if [ -n "$V1_STAGE" ]; then purge_tree "$V1_STAGE" 2>/dev/null || true; fi
        if [ -n "$V1_PRESERVE" ]; then purge_tree "$V1_PRESERVE" 2>/dev/null || true; fi
        if [ "$SANDBOX_MODE" != "1" ]; then
            for _oldlog in "$PREFIX_DIR/var/log/sv/acumen" "$PREFIX_DIR/var/log/sv/acumen-panel"; do
                [ -e "$_oldlog" ] && purge_tree "$_oldlog" 2>/dev/null || true
            done
            if [ "$SERVICE" != "acumen" ] && command -v su >/dev/null 2>&1; then
                timeout 8 su -c "rm -f /data/adb/service.d/acumen.sh" </dev/null 9>&- >/dev/null 2>&1 || true
            fi
        fi
        V1_ACTIVE=0
        MIGRATED_V1=2
        ok "旧版目录、旧服务/面板与迁移临时文件已清理（未保留旧版备份）"
    fi
    install_ok=1

    # ================= 最终大白话使用说明 =================
    FIN_VER=$("$ROOT/bin/acumen" version </dev/null 9>&- 2>/dev/null | awk '{print $NF}')
    cat <<DONE_EOF

============================================================
  知微（Acumen）安装成功！  版本：v$FIN_VER
============================================================
  安装目录：$ROOT
  后台服务：runit 服务名 $SERVICE（进程崩了由 runit 自动拉起）
$([ "$MIGRATED_V1" = "2" ] && echo "  升级迁移：已从 1.x 旧版迁移配置、插件数据与聊天记录；旧版残留已清理，不保留旧版备份。" || true)
  运行方式：$([ "$SUPERVISION_MODE" = "none" ] && echo "未启动（你指定了不启动参数）" || ([ "$SUPERVISION_MODE" = "runit" ] && echo "runit 托管运行中" || echo "直接托管运行中，重开 Termux 后 runit 自动接管"))

【1. 日常开关、帮助与桌面快捷方式（最简单）】
  已写好 11 个快捷方式文件到 $SHORTCUTS_DIR ：
    acumen-启动 / acumen-停止 / acumen-重启 / acumen-状态 / acumen-控制台
    acumen-打开控制台 / acumen-状态并打开 / acumen-日志 / acumen-检查更新 / acumen-doctor / acumen-帮助
  在 Termux 桌面/桌面小组件（Termux:Widget）里添加同名快捷方式，点一下就能用。
  也可以在 Termux 里输入命令（直接输入 acumen 就会列出全部指令）：
    查看帮助  acumen help     （或：$CTL_FILE help）
    启动      acumen start    （或：$CTL_FILE start）
    停止      acumen stop     （或：$CTL_FILE stop）
    重启      acumen restart  （或：$CTL_FILE restart）
    状态      acumen status   （或：$CTL_FILE status）
    日志      acumen logs     （自动隐藏口令）

【2. 打开网页面板（Web 控制台）】
  · 一键打开：点桌面快捷方式「acumen-控制台」，或运行 acumen console（或：$CTL_FILE console）
  · 手动查看：本机地址与登录口令保存在 $ROOT/state/console-url.txt
    （这是带密码的钥匙，切勿发给别人；终端和日志输出默认不回显口令）

【3. 怎么接 QQ 和微信（装好模块就自动连）】
  · QQ：安装并启用「知弦 satori-qq」模块；默认自动跟随模块端口（3001）与令牌，无需手填。
  · 微信：安装并启用「知言 satori-wx」模块；默认自动跟随模块端口（5601）与令牌，无需手填。
  · 在 Web 控制台「设置 → 账号」里打开对应开关即可；留空地址与令牌会自动读取模块设置，
    只有手动填写了地址或访问令牌时才以你的填写为准。
  · 本次接入情况见上方「Satori 连接状态」；模块暂时没开也没关系，开好后会自动重连。
  · 私钥/签名私钥从不打进安装包；所有插件 .apkg 与控制台资源都经过官方密钥签名校验。

【4. 保活与排障】
$(if [ "$KEEPER_MODE" != "none" ]; then echo "  已启用 root 开机守护与电池白名单：重启手机或 Termux 被清理后会自动拉起；你手动点停止后不会偷偷拉起。"; else echo "  未启用 root 守护（不影响正常使用）：已配置 Termux:Boot 开机脚本与唤醒锁。建议到系统「电池」设置里把 Termux 设为「不优化」，并安装 Termux:Boot。"; fi)
  每次打开 Termux 也会自动唤醒并拉起知微（手动停止后不会自动拉起）。
  健康自检命令：acumen doctor（或 $ROOT/bin/acumen doctor --root "$ROOT"）
$([ "$MIGRATED_V1" = "2" ] && echo "  旧版备份：按要求未保留旧版备份（配置、插件数据与聊天记录都已迁移到新版）。" || echo "  安装前文件备份：$backup_dir")
  日志目录：$ROOT/logs
============================================================
DONE_EOF
    exit 0
)

main "$@" </dev/null
exit $?
