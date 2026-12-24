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
