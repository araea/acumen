#!/data/data/com.termux/files/usr/bin/bash
set -euo pipefail
unset ACUMEN_HOME
# 离线演练：只用临时目录、临时签名和假 CLI，不接触本机服务或线上签名密钥。
cd "$(dirname "$0")/.."
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
export PREFIX="$dir/prefix" HOME="$dir/home" FIXTURE="$dir"
export PATH="$PREFIX/bin:$PATH"
mkdir -p "$PREFIX/bin" "$PREFIX/var/lib/acumen" "$HOME"
app="$HOME/it's my app"
mkdir -p "$app"
echo "$app" > "$PREFIX/var/lib/acumen/home"
openssl genpkey -algorithm Ed25519 -out "$dir/key"
openssl pkey -in "$dir/key" -pubout > "$dir/pub"
pub=$(sed -n 2p "$dir/pub")
sed "/^-----BEGIN PUBLIC KEY-----$/ {n;s|.*|$pub|;}" scripts/install.sh > "$dir/install"
cat > "$dir/acumen" <<'BOT'
#!/data/data/com.termux/files/usr/bin/bash
case "$1" in
    --version) echo 1.2.3 ;;
    --install-cli) cp "$0" "$PREFIX/bin/acumen" ;;
    setup) [[ $MODE != setup ]] ;;
    launch) [[ $MODE != launch ]] ;;
    *) exit 1 ;;
esac
BOT
cat > "$PREFIX/bin/curl" <<'CURL'
#!/data/data/com.termux/files/usr/bin/bash
case "${!#}" in
    */update.json)
        case $MODE in
            badsig) jq '.version="9.9.9"' "$FIXTURE/manifest" ;;
            malformed) echo 'not json' ;;
            *) cat "$FIXTURE/manifest" ;;
        esac ;;
    */v1.2.3/acumen-termux-aarch64.gz)
        if [[ $MODE == corrupt ]]; then echo bad; else gzip -c "$FIXTURE/acumen"; fi ;;
    *) exit 12 ;;
esac
CURL
chmod +x "$PREFIX/bin/curl"
sha=$(sha256sum < "$dir/acumen" | cut -d' ' -f1)
printf 'acumen 1.2.3 %s' "$sha" > "$dir/msg"
sig=$(openssl pkeyutl -sign -rawin -inkey "$dir/key" -in "$dir/msg" | base64 -w0)
jq -n --arg sha "$sha" --arg sig "$sig" '{version:"1.2.3",sha256:$sha,signature:$sig}' > "$dir/manifest"
# 一个已签名的旧版本仍不应覆盖更新的程序。并发安装也不能改动程序。
printf '#!%s\necho 1.2.4\n' "$(command -v bash)" > "$app/acumen"
chmod +x "$app/acumen"
if MODE=good bash "$dir/install" > "$dir/out" 2>&1; then exit 4; fi
grep -q '版本过旧' "$dir/out"
[[ $("$app/acumen" --version) == 1.2.4 ]]
if MODE=good flock "$PREFIX/var/lib/acumen/install.lock" bash "$dir/install" > "$dir/out" 2>&1; then exit 5; fi
grep -q '另一个安装正在进行' "$dir/out"
echo 'PASS downgrade and concurrent installation'
echo 'original' > "$app/acumen"
for mode in badsig malformed corrupt setup launch; do
    if MODE=$mode bash "$dir/install" > "$dir/out" 2>&1; then cat "$dir/out"; exit 1; fi
    grep -q '知微安装失败' "$dir/out" || { cat "$dir/out"; exit 2; }
    case "$mode" in setup|launch) grep -q "已恢复原可执行文件" "$dir/out" || { cat "$dir/out"; exit 3; } ;; esac
    [[ $(cat "$app/acumen") == original ]]
    [[ -z $(find "$app" -name '.install.*') ]]
    echo "PASS $mode"
done
MODE=good bash "$dir/install" > "$dir/out" || { cat "$dir/out"; exit 1; }
cmp "$dir/acumen" "$app/acumen"
inode=$(stat -c %i "$app/acumen")
MODE=good bash "$dir/install" > "$dir/out"
[[ $(stat -c %i "$app/acumen") == "$inode" ]]
[[ ! -e $HOME/acumen ]]
echo 'PASS install and reinstall'
