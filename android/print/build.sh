#!/usr/bin/env bash
# 免 Gradle 构建：aapt2 + javac + d8 + apksigner。
#   ./build.sh            只构建
#   ./build.sh --install  构建 + root 安装 + 授予文件访问并打开
set -euo pipefail
cd "$(dirname "$0")"

SDK="${ANDROID_SDK_ROOT:-${ANDROID_HOME:-$HOME/dev/android/sdk}}"
TOOLS="${ANDROID_BUILD_TOOLS:-$SDK/build-tools/35.0.0}"
PLATFORM="${ANDROID_JAR:-$SDK/platforms/android-35/android.jar}"
AAPT2="${AAPT2:-$(command -v aapt2 || true)}"
[[ -x $AAPT2 ]] || AAPT2="$TOOLS/aapt2"
ALIGN="${ZIPALIGN:-$(command -v zipalign || true)}"
[[ -x $ALIGN ]] || ALIGN="$TOOLS/zipalign"
SIGNER_JAR="${APKSIGNER_JAR:-$TOOLS/lib/apksigner.jar}"
D8_JAR="${D8_JAR:-$TOOLS/lib/d8.jar}"
KEY="${ZHIMEI_PRINT_KEYSTORE:-$HOME/.local/share/zhimei-print/signing.p12}"
KEYPASS="${ZHIMEI_PRINT_KEY_PASSWORD_FILE:-$HOME/.local/share/zhimei-print/signing-password}"

for file in "$PLATFORM" "$AAPT2" "$ALIGN" "$SIGNER_JAR" "$D8_JAR"; do
    [[ -e $file ]] || { echo "缺少构建工具：$file" >&2; exit 1; }
done

if [[ ! -f $KEY ]]; then
    umask 077
    mkdir -p "$(dirname "$KEY")"
    openssl rand -hex 20 > "$KEYPASS"
    keytool -genkeypair -keystore "$KEY" -storetype PKCS12 -storepass:file "$KEYPASS" \
        -alias zhimeiprint -keyalg RSA -keysize 2048 -validity 10000 \
        -dname 'CN=Zhimei Print' >/dev/null
fi

rm -rf build && mkdir -p build/classes build/dex build/gen
"$AAPT2" compile --dir res -o build/res.zip
"$AAPT2" link -o build/unsigned.apk -I "$PLATFORM" \
    --manifest AndroidManifest.xml --java build/gen \
    --min-sdk-version 26 --target-sdk-version 35 build/res.zip

find src/java build/gen -name '*.java' > build/sources.txt
javac --release 17 -encoding UTF-8 -nowarn -cp "$PLATFORM" \
    -d build/classes @build/sources.txt
jar cf build/bytecode.jar -C build/classes .
java -cp "$D8_JAR" com.android.tools.r8.D8 --min-api 26 --lib "$PLATFORM" \
    --output build/dex build/bytecode.jar
(cd build/dex && zip -q ../unsigned.apk classes.dex)

"$ALIGN" -f 4 build/unsigned.apk build/aligned.apk
java -jar "$SIGNER_JAR" sign --ks "$KEY" --ks-key-alias zhimeiprint \
    --ks-pass "file:$KEYPASS" --v4-signing-enabled false \
    --out build/ZhimeiPrint.apk build/aligned.apk
cp build/ZhimeiPrint.apk "build/ZhimeiPrint-$(sed -n 's/.*android:versionName="\([^"]*\)".*/\1/p' AndroidManifest.xml | head -1).apk"
printf '\n✅ %s\n' "$PWD/build/ZhimeiPrint.apk"

if [[ ${1:-} == --install || ${ZHIMEI_PRINT_INSTALL:-} == 1 ]]; then
    if ! command -v su >/dev/null || ! su -c true >/dev/null 2>&1; then
        echo "没有 root/su，跳过自动安装" >&2
        exit 0
    fi
    APK="$PWD/build/ZhimeiPrint.apk"
    su -c "cp '$APK' /data/local/tmp/ZhimeiPrint.apk && chmod 644 /data/local/tmp/ZhimeiPrint.apk \
        && pm install -r /data/local/tmp/ZhimeiPrint.apk" >/dev/null
    su -c 'appops set com.zhimei.print MANAGE_EXTERNAL_STORAGE allow' >/dev/null 2>&1 || true
    su -c 'am start -n com.zhimei.print/.MainActivity' >/dev/null 2>&1 || true
    echo "✅ 已安装并授予文件访问"
fi
