package com.zhimei.print;

import android.Manifest;
import android.content.Context;
import android.content.pm.PackageManager;
import android.os.Build;
import android.os.Environment;

import org.json.JSONObject;

import java.io.File;
import java.io.FileOutputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Comparator;
import java.util.Iterator;
import java.util.List;
import java.util.Locale;
import java.util.Set;
import java.util.HashSet;

/**
 * 目录扫描 + 共享打印状态。状态文件是 App 与知微之间唯一的约定：
 * 知微只读它来决定哪些旧纸单可以删；App 负责写，并且只在有变化时写。
 */
final class PaperStore {
    static final String DIR_NAME = "知微纸单";
    static final String STATE_NAME = ".zhimei-print-state.json";
    private static final Object LOCK = new Object();
    private static final long KEEP_UNKNOWN_MS = 120L * 86400_000L;

    private PaperStore() {}

    static File root() {
        return new File(Environment.getExternalStorageDirectory(), "Download/" + DIR_NAME);
    }

    static boolean storageAllowed(Context context) {
        if (Build.VERSION.SDK_INT >= 30) {
            return Environment.isExternalStorageManager();
        }
        return context.checkSelfPermission(Manifest.permission.READ_EXTERNAL_STORAGE)
                == PackageManager.PERMISSION_GRANTED;
    }

    static boolean ensureDirectory() {
        File root = root();
        return root.isDirectory() || root.mkdirs();
    }

    static Snapshot scan(Context context, List<PrintRecords.Record> records) throws Exception {
        synchronized (LOCK) {
            File root = root();
            if (!root.isDirectory() && !root.mkdirs()) {
                throw new IllegalStateException("无法创建 " + root.getAbsolutePath()
                        + "，请授予「所有文件访问」或在文件管理器里先建好目录");
            }
            JSONObject state = load(root);
            JSONObject files = state.optJSONObject("files");
            if (files == null) {
                files = new JSONObject();
                state.put("files", files);
            }
            long now = System.currentTimeMillis();
            List<Paper> unprinted = new ArrayList<>();
            List<Paper> printed = new ArrayList<>();
            Set<String> seen = new HashSet<>();
            boolean dirty = false;
            File[] months = root.listFiles();
            if (months != null) {
                for (File month : months) {
                    if (month.isHidden()) {
                        continue;
                    }
                    if (month.isDirectory()) {
                        File[] papers = month.listFiles();
                        if (papers == null) {
                            continue;
                        }
                        for (File file : papers) {
                            if (!isPdf(file) || file.isHidden()) {
                                continue;
                            }
                            Paper paper = Paper.from(file, month.getName());
                            String key = paper.name;
                            seen.add(key);
                            JSONObject entry = files.optJSONObject(key);
                            boolean current = entry != null
                                    && entry.optLong("mtime", -1) == paper.mtime
                                    && entry.optLong("size", -1) == paper.size;
                            boolean manual = current && entry.optBoolean("manual_unprinted", false);
                            boolean isPrinted = current && !manual
                                    && entry.optLong("printed_at", 0) > 0;
                            if (current) {
                                paper.printed = isPrinted;
                                paper.source = entry.optString("source", "");
                                paper.printedAt = entry.optLong("printed_at", 0);
                                paper.manualUnprinted = manual;
                                paper.pinnedUntil = entry.optLong("pinned_until", 0);
                            }
                            if (!paper.printed && !manual && records != null) {
                                PrintRecords.Record match =
                                        PrintRecords.find(records, paper.name, paper.mtime);
                                if (match != null) {
                                    paper.printed = true;
                                    paper.printedAt = match.time;
                                    paper.source = "cv81";
                                    paper.manualUnprinted = false;
                                    entry = entryFor(paper, now);
                                    entry.put("printed_at", match.time);
                                    entry.put("source", "cv81");
                                    files.put(key, entry);
                                    dirty = true;
                                }
                            }
                            if (paper.printed) {
                                printed.add(paper);
                            } else {
                                unprinted.add(paper);
                            }
                        }
                    } else if (isPdf(month)) {
                        Paper paper = Paper.from(month, "根目录");
                        // 根目录下的 PDF 也纳入扫描；正常不会出现，但手工放进去时不应消失。
                        JSONObject entry = files.optJSONObject(paper.name);
                        boolean current = entry != null
                                && entry.optLong("mtime", -1) == paper.mtime
                                && entry.optLong("size", -1) == paper.size;
                        paper.printed = current && !entry.optBoolean("manual_unprinted", false)
                                && entry.optLong("printed_at", 0) > 0;
                        if (paper.printed) {
                            paper.printedAt = entry.optLong("printed_at", 0);
                            paper.source = entry.optString("source", "");
                        } else if (records != null && (entry == null
                                || !entry.optBoolean("manual_unprinted", false))) {
                            PrintRecords.Record match =
                                    PrintRecords.find(records, paper.name, paper.mtime);
                            if (match != null) {
                                paper.printed = true;
                                paper.printedAt = match.time;
                                paper.source = "cv81";
                                JSONObject fresh = entryFor(paper, now);
                                fresh.put("printed_at", match.time);
                                fresh.put("source", "cv81");
                                files.put(paper.name, fresh);
                                dirty = true;
                            }
                        }
                        if (paper.printed) {
                            printed.add(paper);
                        } else {
                            unprinted.add(paper);
                        }
                        seen.add(paper.name);
                    }
                }
            }
            prune(files, seen, now);
            unprinted.sort(Comparator.comparingLong((Paper paper) -> paper.mtime));
            printed.sort((left, right) -> Long.compare(right.mtime, left.mtime));
            if (dirty) {
                save(root, state);
            }
            return new Snapshot(unprinted, printed, root, state);
        }
    }

    static void mark(Context context, Paper paper, boolean printed, String source) throws Exception {
        synchronized (LOCK) {
            File root = root();
            JSONObject state = load(root);
            JSONObject files = state.optJSONObject("files");
            if (files == null) {
                files = new JSONObject();
                state.put("files", files);
            }
            JSONObject entry = entryFor(paper, System.currentTimeMillis());
            entry.put("printed_at", printed ? System.currentTimeMillis() : 0);
            entry.put("source", source == null ? "" : source);
            entry.put("manual_unprinted", !printed);
            entry.put("pinned_until", 0);
            files.put(paper.name, entry);
            save(root, state);
            paper.printed = printed;
            paper.printedAt = entry.optLong("printed_at", 0);
            paper.source = entry.optString("source", "");
            paper.manualUnprinted = !printed;
            paper.pinnedUntil = 0;
        }
    }

    static void markAll(Context context, List<Paper> papers, boolean printed, String source)
            throws Exception {
        synchronized (LOCK) {
            File root = root();
            JSONObject state = load(root);
            JSONObject files = state.optJSONObject("files");
            if (files == null) {
                files = new JSONObject();
                state.put("files", files);
            }
            long now = System.currentTimeMillis();
            for (Paper paper : papers) {
                JSONObject entry = entryFor(paper, now);
                entry.put("printed_at", printed ? now : 0);
                entry.put("source", source == null ? "" : source);
                entry.put("manual_unprinted", !printed);
                entry.put("pinned_until", 0);
                files.put(paper.name, entry);
                paper.printed = printed;
                paper.printedAt = printed ? now : 0;
                paper.source = source == null ? "" : source;
                paper.manualUnprinted = !printed;
                paper.pinnedUntil = 0;
            }
            save(root, state);
        }
    }

    static void pin(Context context, Paper paper) throws Exception {
        synchronized (LOCK) {
            File root = root();
            JSONObject state = load(root);
            JSONObject files = state.optJSONObject("files");
            if (files == null) {
                files = new JSONObject();
                state.put("files", files);
            }
            JSONObject entry = files.optJSONObject(paper.name);
            if (entry == null
                    || entry.optLong("mtime", -1) != paper.mtime
                    || entry.optLong("size", -1) != paper.size) {
                entry = entryFor(paper, System.currentTimeMillis());
            }
            entry.put("pinned_until", System.currentTimeMillis() + 15L * 60_000L);
            // 未打印的也留一条记录，知微就知道这一份正在被预览使用。
            if (!entry.has("printed_at")) {
                entry.put("printed_at", 0);
            }
            files.put(paper.name, entry);
            save(root, state);
            paper.pinnedUntil = entry.optLong("pinned_until", 0);
        }
    }

    static void unpin(Context context, Paper paper) {
        try {
            synchronized (LOCK) {
                File root = root();
                JSONObject state = load(root);
                JSONObject files = state.optJSONObject("files");
                if (files == null) {
                    return;
                }
                JSONObject entry = files.optJSONObject(paper.name);
                if (entry == null) {
                    return;
                }
                entry.put("pinned_until", 0);
                save(root, state);
                paper.pinnedUntil = 0;
            }
        } catch (Exception ignored) {
            // 取消 pin 失败只会让知微晚一点清理，不影响打印。
        }
    }

    private static JSONObject entryFor(Paper paper, long now) {
        JSONObject entry = new JSONObject();
        try {
            entry.put("order", paper.order);
            entry.put("kind", paper.kind);
            entry.put("mtime", paper.mtime);
            entry.put("size", paper.size);
            entry.put("printed_at", 0);
            entry.put("source", "");
            entry.put("manual_unprinted", false);
            entry.put("pinned_until", 0);
            entry.put("last_seen", now);
        } catch (Exception ignored) {
            // 固定键，不会失败。
        }
        return entry;
    }

    private static void prune(JSONObject files, Set<String> seen, long now) {
        Iterator<String> keys = files.keys();
        List<String> remove = new ArrayList<>();
        while (keys.hasNext()) {
            String key = keys.next();
            if (seen.contains(key)) {
                JSONObject entry = files.optJSONObject(key);
                if (entry != null) {
                    try {
                        entry.put("last_seen", now);
                    } catch (Exception ignored) {
                        // 固定键，不会失败。
                    }
                }
                continue;
            }
            JSONObject entry = files.optJSONObject(key);
            long lastSeen = entry == null ? 0 : entry.optLong("last_seen", 0);
            if (lastSeen > 0 && now - lastSeen > KEEP_UNKNOWN_MS) {
                remove.add(key);
            }
        }
        for (String key : remove) {
            files.remove(key);
        }
    }

    private static JSONObject load(File root) {
        File file = new File(root, STATE_NAME);
        if (!file.isFile()) {
            JSONObject empty = new JSONObject();
            try {
                empty.put("version", 1);
                empty.put("files", new JSONObject());
            } catch (Exception ignored) {
                // 固定键，不会失败。
            }
            return empty;
        }
        try {
            byte[] raw = java.nio.file.Files.readAllBytes(file.toPath());
            JSONObject state = new JSONObject(new String(raw, StandardCharsets.UTF_8));
            if (state.optInt("version", 0) != 1) {
                return empty();
            }
            if (state.optJSONObject("files") == null) {
                state.put("files", new JSONObject());
            }
            return state;
        } catch (Exception error) {
            // 状态文件坏了不能把纸单当成未打印后误删；保留旧文件，返回空状态只影响本次显示。
            return empty();
        }
    }

    private static JSONObject empty() {
        JSONObject state = new JSONObject();
        try {
            state.put("version", 1);
            state.put("files", new JSONObject());
        } catch (Exception ignored) {
            // 固定键，不会失败。
        }
        return state;
    }

    private static void save(File root, JSONObject state) throws Exception {
        state.put("version", 1);
        state.put("updated_at", System.currentTimeMillis());
        File target = new File(root, STATE_NAME);
        File temporary = new File(root, STATE_NAME + ".tmp-" + android.os.Process.myPid()
                + "-" + System.nanoTime());
        byte[] raw = state.toString(2).getBytes(StandardCharsets.UTF_8);
        try (FileOutputStream out = new FileOutputStream(temporary)) {
            out.write(raw);
            out.getFD().sync();
        }
        if (!temporary.renameTo(target)) {
            // 极少数 FUSE 实现不让 rename 覆盖；先删再改名，失败时保留临时文件。
            if (!target.delete() || !temporary.renameTo(target)) {
                //noinspection ResultOfMethodCallIgnored
                temporary.delete();
                throw new IllegalStateException("打印状态写不进去：" + target.getAbsolutePath());
            }
        }
        // Termux 是另一个 UID；状态文件必须让同一存储组里的知微也能读。
        // FUSE 会按挂载策略映射，失败也不影响 App 自己继续用。
        //noinspection ResultOfMethodCallIgnored
        target.setReadable(true, false);
    }

    private static boolean isPdf(File file) {
        return file.isFile() && file.getName().toLowerCase(Locale.ROOT).endsWith(".pdf")
                && !file.getName().startsWith(".");
    }

    static final class Snapshot {
        final List<Paper> unprinted;
        final List<Paper> printed;
        final File root;
        final JSONObject state;

        Snapshot(List<Paper> unprinted, List<Paper> printed, File root, JSONObject state) {
            this.unprinted = unprinted;
            this.printed = printed;
            this.root = root;
            this.state = state;
        }
    }
}
