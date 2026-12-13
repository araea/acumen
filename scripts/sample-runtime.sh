#!/system/bin/sh
# shellcheck shell=bash
# 在 Android root shell 下按相同窗口对照 CPU 与 I/O。只读 /proc，无驻留任务。
set -u
seconds=${1:-185}
case $seconds in
    ''|*[!0-9]*|0) echo "用法 sh sample-runtime.sh [正整数秒数]" >&2; exit 2 ;;
esac
[ "$(id -u)" = 0 ] || { echo "请在 Android root shell 下运行。" >&2; exit 2; }
sv=/data/data/com.termux/files/usr/var/service

sample() {
    local name=$1 file=$2 pid
    read -r pid 2>/dev/null < "$file" || return
    case $pid in ''|*[!0-9]*) return ;; esac
    # 去掉 pid 和带括号的 comm。第 12 到 15 项为 CPU 计数，第 20 项为启动时间。
    awk -v name="$name" -v pid="$pid" '
        FNR == 1 && FILENAME ~ /\/stat$/ {
            sub(/^.*\) /, "")
            ticks=$12+$13+$14+$15
            start=$20
        }
        $1 == "rchar:" {r=$2}
        $1 == "write_bytes:" {w=$2}
        $1 == "VmRSS:" {rss=$2}
        END {if (start && rss) printf "%s %s %s %.0f %s %s %s\n",name,pid,start,ticks,r,w,rss}
    ' "/proc/$pid/stat" "/proc/$pid/io" "/proc/$pid/status" 2>/dev/null
}

snapshot() {
    sample qq /data/adb/satori-qq/guard.pid
    sample wx /data/adb/satori-wx/guard.pid
    sample keeper /data/local/tmp/acumen-keeper.pid
    sample bot "$sv/acumen/supervise/pid"
    sample panel "$sv/acumen-panel/supervise/pid"
}

first=$(snapshot)
sleep "$seconds" || exit 1
second=$(snapshot)
# Android arm64 的 /proc 进程计时为每秒 100 个单位。CPU 包含已回收子进程。
printf '%s\n---\n%s\n' "$first" "$second" | awk '
    BEGIN {n=split("qq wx keeper bot panel",names," ")}
    /^---$/ {after=1;next}
    NF==7 && !after {id[$1]=$2 "/" $3; t[$1]=$4;r[$1]=$5;w[$1]=$6}
    NF==7 && after && id[$1]==($2 "/" $3) {
        row[$1]=sprintf("%-8s %7.2f %14.0f %14.0f %10d",$1,($4-t[$1])/100,$5-r[$1],$6-w[$1],$7)
    }
    END {
        print "service    cpu_s    rchar_bytes    write_bytes    rss_KiB"
        for(i=1;i<=n;i++) print (names[i] in row ? row[names[i]] : names[i] "  unavailable or restarted")
    }
'
