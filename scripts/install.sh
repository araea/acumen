#!/data/data/com.termux/files/usr/bin/bash
# 在 Termux 中运行。整段读完再执行，避免下游命令吃掉 curl | bash 的输入。
# curl -fsSL https://github.com/araea/acumen/releases/latest/download/install.sh | bash
main() (
    set -uo pipefail
    umask 077
    local prefix=${PREFIX:-/data/data/com.termux/files/usr}
    local app=${ACUMEN_HOME:-} manifest=https://github.com/araea/acumen/releases/latest/download/update.json
    local mirrors=(https://120.26.241.127/bot-updates/acumen/ "" https://gh-proxy.com/ https://cdn.gh-proxy.com/ https://gh.llkk.cc/ https://ghproxy.net/ https://ghfast.top/)
    local home_file=$prefix/var/lib/acumen/home cli=$prefix/bin/acumen
    local tmp version url sha sig mirror current='' old_home='' swapped=0 started=0

    fail() { echo "知微安装失败：$*" >&2; exit 1; }
    [[ $prefix == /data/data/com.termux/* && -d $prefix/bin && $EUID != 0 ]] ||
        fail "请直接在 Termux 中运行，不要在 root shell 中运行。"
    [[ $(uname -m) == aarch64 ]] || fail "仅支持 arm64（aarch64）。"
    local missing=() pair
    for pair in curl:curl jq:jq openssl:openssl-tool gzip:gzip flock:util-linux; do
        command -v "${pair%:*}" >/dev/null || missing+=("${pair#*:}")
    done
    if ((${#missing[@]})); then
        pkg install -y "${missing[@]}" </dev/null || fail "基础依赖未装好，请检查 Termux 软件源。"
    fi

    mkdir -p "${home_file%/*}" || fail "无法创建管理目录。"
    exec 9>"${home_file%/*}/install.lock" || fail "不能创建安装锁。"
    flock -n 9 || fail "另一个安装正在进行。"
    if [[ -s $home_file ]]; then IFS= read -r old_home < "$home_file" || :; fi
    [[ -n $app ]] || app=${old_home:-$HOME/acumen}
    [[ $app != *$'\n'* && -n $app ]] || fail "安装目录无效。"
    mkdir -p -- "$app" || fail "不能创建目录 $app"
    app=$(cd -- "$app" && pwd -P) || fail "无法进入安装目录。"
    export ACUMEN_HOME="$app"
    tmp=$(mktemp -d "$app/.install.XXXXXXXX") || fail "无法创建临时目录。"
    # shellcheck disable=SC2329 # EXIT trap
    cleanup() {
        local rc=$?
        trap - EXIT
        if ((rc && swapped)) && [[ -f $tmp/previous ]]; then
            if mv -f "$tmp/previous" "$app/acumen"; then
                echo "已恢复原可执行文件，配置与数据保留。" >&2
                "$app/acumen" --install-cli </dev/null 9>&- || :
                if ((started)); then "$cli" restart </dev/null 9>&- || echo "请检查 acumen log。" >&2; fi
            else
                echo "未能恢复，原文件保留在 $tmp/previous" >&2
                exit "$rc"
            fi
        fi
        rm -rf -- "$tmp"
        exit "$rc"
    }
    trap cleanup EXIT
    trap 'exit 130' INT TERM HUP

    # 与 src/release.rs 共用 Ed25519 公钥。下载地址从已验签的版本推导，不接受镜像改写。
    cat > "$tmp/public.pem" <<'KEY'
-----BEGIN PUBLIC KEY-----
MCowBQYDK2VwAyEAz36pzAfcVcFBl4t1IllicFoa7vM2zlfbIk8JGSha02M=
-----END PUBLIC KEY-----
KEY
    verified_manifest() {
        local info endpoint=$1$manifest
        if [[ $1 == "${mirrors[0]}" ]]; then endpoint=${1}latest/update.json; fi
        info=$(curl -fsSL --proto '=https' --proto-redir '=https' --connect-timeout 8 --max-time 20 \
            --max-filesize 65536 "$endpoint") || return 1
        version=$(jq -er '.version' <<< "$info") && [[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || return 1
        sha=$(jq -er '.sha256' <<< "$info") && [[ $sha =~ ^[a-f0-9]{64}$ ]] || return 1
        sig=$(jq -er '.signature' <<< "$info") || return 1
        printf '%s' "$sig" | base64 -d > "$tmp/sig" || return 1
        printf 'acumen %s %s' "$version" "$sha" > "$tmp/message" || return 1
        openssl pkeyutl -verify -pubin -inkey "$tmp/public.pem" -rawin -in "$tmp/message" \
            -sigfile "$tmp/sig" >/dev/null 2>&1
    }
    echo "正在获取并验证发布清单 …"
    local verified=0
    if [[ -x $app/acumen ]]; then current=$(timeout 15 "$app/acumen" --version 2>/dev/null) || current=''; fi
    for mirror in "${mirrors[@]}"; do
        verified_manifest "$mirror" || continue
        if [[ -n $current && $(printf '%s\n' "$version" "$current" | sort -V | tail -1) != "$version" ]]; then
            continue
        fi
        verified=1
        break
    done
    ((verified)) || fail "清单不可用、签名无效或版本过旧，未替换程序。"
    if [[ $current == "$version" && $(sha256sum < "$app/acumen" | cut -d' ' -f1) == "$sha" ]]; then
        echo "已是最新版本 $version，检查部署环境。"
    else
        echo "正在下载知微 $version …"
        url="https://github.com/araea/acumen/releases/download/v$version/acumen-termux-aarch64.gz"
        local got=0 endpoint
        for mirror in "${mirrors[@]}"; do
            endpoint=$mirror$url
            if [[ $mirror == "${mirrors[0]}" ]]; then
                endpoint=${mirror}v$version/acumen-termux-aarch64.gz
            fi
            if curl -fL --proto '=https' --proto-redir '=https' --connect-timeout 8 --max-time 900 \
                --speed-limit 49152 --speed-time 30 --max-filesize 134217728 --progress-bar "$endpoint" |
                gzip -dc 2>/dev/null | head -c 268435457 > "$tmp/acumen" &&
                [[ $(sha256sum < "$tmp/acumen" | cut -d' ' -f1) == "$sha" ]]; then
                got=1
                break
            fi
            echo "下载或校验失败，尝试下一个来源 …" >&2
        done
        ((got)) || fail "没有下载到校验正确的版本。"
        chmod 700 "$tmp/acumen" && [[ $(timeout 15 "$tmp/acumen" --version) == "$version" ]] ||
            fail "可执行文件自检失败。"
        if [[ -f $app/acumen ]]; then cp -p "$app/acumen" "$tmp/previous" || fail "无法备份原版本。"; fi
        swapped=1
        mv -f "$tmp/acumen" "$app/acumen" || fail "无法替换程序。"
    fi

    # 不让 runit 或开机守护继承安装锁。launch 对比运行中的 inode，只在确实换版时重启。
    "$app/acumen" --install-cli 9>&- || fail "写入管理命令失败。"
    "$cli" setup </dev/null 9>&- || fail "环境检查未通过，详见上面的提示。"
    started=1
    "$cli" launch </dev/null 9>&- || fail "启动未通过就绪检查。"
    echo "已安装知微 $version 到 $app。用 acumen status 查看连接，acumen help 查看全部命令。"
)
main "$@" </dev/null
