package com.zhimei.print;

import android.content.Context;

import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.TimeUnit;

/** 只在需要读 cv81 打印记录/自动授权存储时调用 root；不常驻，不执行用户输入。 */
final class RootShell {
    private static final Object LOCK = new Object();
    private static volatile boolean available;
    private static volatile long checkedAt;

    private RootShell() {}

    static boolean available(Context context) {
        return available(context, false);
    }

    static boolean available(Context context, boolean force) {
        long now = System.currentTimeMillis();
        synchronized (LOCK) {
            if (!force && checkedAt != 0 && now - checkedAt < 60_000) {
                return available;
            }
        }
        boolean ok = false;
        try {
            Result result = run("id", 4);
            ok = result.code == 0 && result.output.contains("uid=0");
            android.util.Log.d("ZhimeiPrint", "root id: code=" + result.code
                    + " out=" + result.output.trim());
        } catch (Exception error) {
            android.util.Log.w("ZhimeiPrint", "root check failed", error);
            ok = false;
        }
        synchronized (LOCK) {
            available = ok;
            checkedAt = System.currentTimeMillis();
        }
        return ok;
    }

    static Result run(String command, int timeoutSeconds) throws Exception {
        return run(command, timeoutSeconds, false);
    }

    static Result run(String command, int timeoutSeconds, boolean globalMount) throws Exception {
        if (globalMount) {
            Result first = runOnce(command, timeoutSeconds, true);
            // KernelSU 用 -M；Magisk/其他实现不认识时退回默认命名空间。
            if (first.code != 255 || !first.output.contains("Unrecognized option")) {
                return first;
            }
        }
        return runOnce(command, timeoutSeconds, false);
    }

    private static Result runOnce(String command, int timeoutSeconds, boolean mountMaster)
            throws Exception {
        Exception last = null;
        Process process = null;
        for (String su : new String[]{"/system/bin/su", "/system/xbin/su", "su"}) {
            try {
                ProcessBuilder builder = mountMaster
                        ? new ProcessBuilder(su, "-M", "-c", command)
                        : new ProcessBuilder(su, "-c", command);
                process = builder.redirectErrorStream(true).start();
                break;
            } catch (Exception error) {
                last = error;
            }
        }
        if (process == null) {
            throw last == null ? new IllegalStateException("找不到 su") : last;
        }
        final Process child = process;
        ByteArrayOutputStream output = new ByteArrayOutputStream();
        Thread reader = new Thread(() -> {
            try (InputStream in = child.getInputStream()) {
                byte[] buffer = new byte[4096];
                int count;
                while ((count = in.read(buffer)) >= 0) {
                    synchronized (output) {
                        output.write(buffer, 0, count);
                    }
                }
            } catch (Exception ignored) {
                // 进程被超时杀掉时读线程也会结束；调用方按退出码/超时判断。
            }
        }, "root-reader");
        reader.setDaemon(true);
        reader.start();
        if (!process.waitFor(timeoutSeconds, TimeUnit.SECONDS)) {
            process.destroyForcibly();
            throw new IllegalStateException("root 命令超时");
        }
        reader.join(1000);
        String text;
        synchronized (output) {
            text = output.toString(StandardCharsets.UTF_8.name());
        }
        return new Result(process.exitValue(), text);
    }

    static final class Result {
        final int code;
        final String output;

        Result(int code, String output) {
            this.code = code;
            this.output = output;
        }
    }
}
