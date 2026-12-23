#!/system/bin/sh
# 知微 V3（~/dev/acumen3，runit 服务 acumen3）的 root 守护：
# 开机把 Termux 与 runit 监督树 / 知微拉起来；Termux 被系统清掉后再拉回来并补唤醒锁。
# 安装：cp scripts/v3/keeper.sh /data/adb/service.d/acumen.sh && chmod 0755 ...
# 手动：sh acumen.sh | restart | stop | status
#
# 分工：宿主进程崩了由 runit 拉起；这里只管 runit 管不到的一层——Termux 整个应用没了。
# 用户执行 acumen stop 会在服务目录留下 down 标记，守护看到就不再拉起；系统设置里
# 「强行停止」Termux 也算主动停，不自动拉。
PKG=com.termux
P=/data/data/com.termux/files/usr
SV=$P/var/service/acumen3
BASE=/data/local/tmp/acumen3-keeper
LOG=$BASE.log
PID=$BASE.pid
STATUS=$BASE.status
INTERVAL=60

log() {
    echo "$(date '+%F %T') $*" >> "$LOG"
    if [ "$(stat -c %s "$LOG" 2>/dev/null || echo 0)" -gt 262144 ]; then
        tail -n 300 "$LOG" > "$LOG.tmp" && mv -f "$LOG.tmp" "$LOG"
    fi
    chmod 0644 "$LOG" 2>/dev/null
}

running() {
    local cmd path action
    read -r p 2>/dev/null < "$PID" || return 1
    case $p in ''|*[!0-9]*) return 1 ;; esac
    [ "$p" -gt 1 ] && [ "$p" != "$$" ] || return 1
    {
        IFS= read -r -d '' cmd && IFS= read -r -d '' path && IFS= read -r -d '' action
    } 2>/dev/null < "/proc/$p/cmdline" || return 1
    [ "$path" = "$0" ] && [ "$action" = loop ]
}

unlocked() { [ -x "$P/bin/sh" ]; }

wants_bot() { [ -d "$SV" ] && [ ! -e "$SV/down" ]; }

runsvdir_alive() {
    local pid cmd
    read -r pid 2>/dev/null < "$P/var/run/service-daemon.pid" || return 1
    case $pid in ''|*[!0-9]*) return 1 ;; esac
    IFS= read -r -d '' cmd 2>/dev/null < "/proc/$pid/cmdline" && [ "${cmd##*/}" = runsvdir ]
}

force_stopped() { dumpsys package "$PKG" 2>/dev/null | grep -q ' stopped=true'; }

wakelock_held() { dumpsys power 2>/dev/null | grep -q "termux:service-wakelock' ACQ="; }

exempt() {
    local uid
    exempt_ok=0
    if dumpsys deviceidle whitelist 2>/dev/null | grep -Fq ",$PKG," ||
        { dumpsys deviceidle whitelist "+$PKG" >/dev/null 2>&1 &&
          dumpsys deviceidle whitelist 2>/dev/null | grep -Fq ",$PKG,"; }; then exempt_ok=1; fi
    cmd appops set "$PKG" RUN_ANY_IN_BACKGROUND allow >/dev/null 2>&1
    cmd appops set "$PKG" RUN_IN_BACKGROUND allow >/dev/null 2>&1
    case $(am get-standby-bucket "$PKG" 2>/dev/null) in
        5|10) ;;
        *) am set-standby-bucket "$PKG" active >/dev/null 2>&1 ;;
    esac
    uid=$(stat -c %u "/data/data/$PKG" 2>/dev/null)
    case "$uid" in ''|*[!0-9]*) return ;; esac
    cmd netpolicy list restrict-background-whitelist 2>/dev/null | grep -qw "$uid" ||
        cmd netpolicy add restrict-background-whitelist "$uid" >/dev/null 2>&1
}

wake_in_termux() {
    am startservice --user 0 -n "$PKG/com.termux.app.RunCommandService" \
        -a com.termux.RUN_COMMAND \
        --es com.termux.RUN_COMMAND_PATH "$P/bin/acumen" \
        --esa com.termux.RUN_COMMAND_ARGUMENTS wake \
        --ez com.termux.RUN_COMMAND_BACKGROUND true >/dev/null 2>&1
}

revive() {
    log "拉起：$1"
    wake_in_termux
    sleep 15
    runsvdir_alive && return 0
    wants_bot && ! force_stopped || return 1
    am start --user 0 -n "$PKG/com.termux.app.TermuxActivity" >/dev/null 2>&1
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
        echo "runit=$tree"
        echo "wakelock=$held"
        echo "exempt=$exempt_ok"
    } > "$STATUS.tmp" && mv -f "$STATUS.tmp" "$STATUS"
    chmod 0644 "$STATUS" 2>/dev/null
}

loop() {
    if [ -x /system/bin/flock ]; then
        exec 9<>/data/adb/acumen3-keeper.lock
        /system/bin/flock -n 0 <&9 || exit 1
    fi
    umask 022
    echo $$ > "$PID"
    chmod 0644 "$PID"
    until [ "$(getprop sys.boot_completed)" = 1 ] && unlocked; do sleep 10; done
    log "守护启动（pid $$）"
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
    if running; then
        kill -9 -- "-$p" 2>/dev/null || kill -9 "$p" 2>/dev/null
    fi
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
        cat "$STATUS" 2>/dev/null
        tail -n 5 "$LOG" 2>/dev/null
        ;;
    loop) loop ;;
esac
