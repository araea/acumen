package com.zhimei.print;

import java.io.File;
import java.text.SimpleDateFormat;
import java.util.Date;
import java.util.Locale;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** 一份纸单在磁盘上的事实，以及当前这份文件对应的打印状态。 */
final class Paper {
    private static final Pattern NAME =
            Pattern.compile("^(出库单|配送单|纸单)-(.+)-(\\d{8})\\.pdf$", Pattern.CASE_INSENSITIVE);
    private static final SimpleDateFormat DAY =
            new SimpleDateFormat("yyyy-MM-dd", Locale.CHINA);
    private static final SimpleDateFormat CLOCK =
            new SimpleDateFormat("MM-dd HH:mm", Locale.CHINA);

    final File file;
    final String name;
    final String month;
    final String kind;
    final String order;
    final String day;
    final long mtime;
    final long size;
    final long mtimeForLabel;

    boolean printed;
    String source = "";
    long printedAt;
    boolean manualUnprinted;
    long pinnedUntil;

    private Paper(File file, String month, String kind, String order, String day,
                  long mtime, long size) {
        this.file = file;
        this.name = file.getName();
        this.month = month;
        this.kind = kind;
        this.order = order;
        this.day = day;
        this.mtime = mtime;
        this.size = size;
        this.mtimeForLabel = mtime;
    }

    static Paper from(File file, String month) {
        long mtime = file.lastModified();
        long size = file.length();
        Matcher matcher = NAME.matcher(file.getName());
        String kind;
        String order;
        String day;
        if (matcher.matches()) {
            kind = matcher.group(1);
            order = matcher.group(2);
            day = matcher.group(3);
        } else {
            String stem = file.getName();
            if (stem.toLowerCase(Locale.ROOT).endsWith(".pdf")) {
                stem = stem.substring(0, stem.length() - 4);
            }
            kind = stem.startsWith("配送单") ? "配送单"
                    : stem.startsWith("纸单") ? "纸单" : "出库单";
            order = stem;
            day = new SimpleDateFormat("yyyyMMdd", Locale.CHINA).format(new Date(mtime));
        }
        return new Paper(file, month, kind, order, day, mtime, size);
    }

    String dayLabel() {
        if (day != null && day.matches("\\d{8}")) {
            return day.substring(0, 4) + "-" + day.substring(4, 6) + "-" + day.substring(6);
        }
        return DAY.format(new Date(mtime));
    }

    String timeLabel() {
        return CLOCK.format(new Date(mtimeForLabel));
    }

    String sizeLabel() {
        if (size < 1024) {
            return size + " B";
        }
        if (size < 1024 * 1024) {
            return String.format(Locale.CHINA, "%.0f KB", size / 1024.0);
        }
        return String.format(Locale.CHINA, "%.1f MB", size / (1024.0 * 1024.0));
    }

    String statusLabel() {
        return printed ? "已打印" : "未打印";
    }

    String title() {
        return kind + " · " + order;
    }

    String subtitle() {
        return "出单 " + dayLabel() + " · 落盘 " + timeLabel() + " · " + sizeLabel();
    }

    String spoken() {
        String state = printed ? "已打印" : "未打印";
        String when = printedAt > 0 ? "，打印于 " + CLOCK.format(new Date(printedAt)) : "";
        return title() + "，" + dayLabel() + "，" + state + when;
    }

    boolean sameVersion(long mtime, long size) {
        return this.mtime == mtime && this.size == size;
    }
}
