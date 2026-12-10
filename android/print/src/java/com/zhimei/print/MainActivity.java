package com.zhimei.print;

import android.Manifest;
import android.app.Activity;
import android.app.Dialog;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.provider.Settings;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowManager;
import android.view.accessibility.AccessibilityNodeInfo;
import android.widget.AbsListView;
import android.widget.BaseAdapter;
import android.widget.CheckBox;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.ProgressBar;
import android.widget.ScrollView;
import android.widget.Space;
import android.widget.TextView;
import android.widget.Toast;

import java.io.File;
import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Date;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * 知微打印：扫描纸单目录、核对华为出纸记录、把一批 PDF 逐个交给打印预览。
 *
 * <p>没有 Service、没有 FileObserver、没有网络权限。App 只做三件事：</p>
 * 1. 打开/回到前台时扫描目录；
 * 2. 用 cv81.db 的 NAME + TIME 判断是否真的出纸，对不上就保持未打印；
 * 3. 用户点打印后，一次只拉起一个 ACTION_VIEW，返回后自动核对并弹下一份。
 */
public final class MainActivity extends Activity {
    static final String HUAWEI_PKG = "com.huawei.smarthome";
    static final String HUAWEI_ACTIVITY =
            "com.huawei.smarthome.activity.PrinterLauncherActivity";
    private static final int REQ_PRINT = 41;
    private static final int REQ_STORAGE = 42;
    private static final int REQ_LEGACY_STORAGE = 43;
    private static final int TAB_UNPRINTED = 0;
    private static final int TAB_PRINTED = 1;

    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService io = Executors.newSingleThreadExecutor();
    private final Set<String> selected = new HashSet<>();
    private final SimpleDateFormat clock =
            new SimpleDateFormat("HH:mm", Locale.CHINA);

    private M3 ui;
    private FrameLayout root;
    private LinearLayout page;
    private TextView title;
    private TextView subtitle;
    private TextView status;
    private ImageView refresh;
    private ImageView settings;
    private LinearLayout notice;
    private ImageView noticeIcon;
    private TextView noticeText;
    private TextView noticeAction;
    private LinearLayout hero;
    private TextView heroLabel;
    private TextView heroCount;
    private TextView heroHint;
    private TextView heroButton;
    private TextView tabUnprinted;
    private TextView tabPrinted;
    private ListView list;
    private LinearLayout empty;
    private ImageView emptyIcon;
    private TextView emptyTitle;
    private TextView emptyBody;
    private TextView emptyAction;
    private TextView selection;
    private TextView selectAll;
    private TextView markSelected;
    private TextView print;
    private ProgressBar progress;

    private PaperAdapter adapter;
    private PaperStore.Snapshot snapshot;
    private List<Paper> visible = new ArrayList<>();
    private List<PrintRecords.Record> records;
    private String recordError;
    private String storageError;
    private boolean localRoot;
    private boolean scanning;
    private int tab = TAB_UNPRINTED;
    private int generation;

    private List<Paper> queue;
    private int queueIndex;
    private Paper current;
    private boolean waitingForPreview;
    private boolean verifying;
    private boolean launching;
    private int verifyGeneration;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        ui = M3.of(this);
        if (savedInstanceState != null) {
            tab = savedInstanceState.getInt("tab", TAB_UNPRINTED);
            ArrayList<String> saved = savedInstanceState.getStringArrayList("selected");
            if (saved != null) {
                selected.addAll(saved);
            }
        }
        buildUi();
        M3.edgeToEdge(this, root);
        setContentView(root);
        if (!PaperStore.storageAllowed(this)) {
            tryGrantStorage();
        } else {
            scan(true);
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (waitingForPreview) {
            // 从华为预览回来：先核对真正出纸，不猜、也不立刻弹下一份。
            waitingForPreview = false;
            verifyCurrent();
            return;
        }
        if (!scanning && !verifying) {
            scan(false);
        }
    }

    @Override
    protected void onDestroy() {
        generation++;
        verifyGeneration++;
        io.shutdownNow();
        super.onDestroy();
    }

    @Override
    protected void onSaveInstanceState(Bundle outState) {
        outState.putInt("tab", tab);
        outState.putStringArrayList("selected", new ArrayList<>(selected));
        super.onSaveInstanceState(outState);
    }

    @Override
    public void onBackPressed() {
        if (queue != null) {
            confirmStopQueue();
            return;
        }
        if (tab == TAB_PRINTED) {
            setTab(TAB_UNPRINTED);
            return;
        }
        super.onBackPressed();
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode == REQ_STORAGE && Build.VERSION.SDK_INT >= 30) {
            if (PaperStore.storageAllowed(this)) {
                scan(true);
            }
        }
        // 打印结果不从 resultCode 推断：Huawei 不保证返回值，onResume 统一查 cv81.db。
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions,
                                           int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode == REQ_LEGACY_STORAGE && PaperStore.storageAllowed(this)) {
            scan(true);
        }
    }

    // ------------------------------------------------------------------ 页面

    private void buildUi() {
        root = new FrameLayout(this);
        root.setBackgroundColor(ui.surface);
        page = new LinearLayout(this);
        page.setOrientation(LinearLayout.VERTICAL);
        root.addView(page, match());

        page.addView(buildHeader(), new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        notice = buildNotice();
        page.addView(notice);

        page.addView(buildTabs(), new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        FrameLayout listHost = new FrameLayout(this);
        LinearLayout.LayoutParams listParams = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f);
        page.addView(listHost, listParams);

        list = new ListView(this);
        list.setDivider(null);
        list.setDividerHeight(0);
        list.setSelector(android.R.color.transparent);
        list.setVerticalScrollBarEnabled(false);
        list.setClipToPadding(false);
        list.setPadding(ui.dp(12), ui.dp(4), ui.dp(12), ui.dp(28));
        list.setCacheColorHint(Color.TRANSPARENT);
        list.setOverScrollMode(View.OVER_SCROLL_IF_CONTENT_SCROLLS);
        list.setLayoutParams(match());
        listHost.addView(list);

        empty = buildEmpty();
        listHost.addView(empty, match());
        list.setEmptyView(empty);

        adapter = new PaperAdapter();
        list.setAdapter(adapter);

        page.addView(buildBottom(), new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        progress = new ProgressBar(this, null, android.R.attr.progressBarStyleSmall);
        progress.getIndeterminateDrawable().setTint(ui.primary);
        progress.setVisibility(View.GONE);
        FrameLayout.LayoutParams progressParams = new FrameLayout.LayoutParams(
                ui.dp(22), ui.dp(22));
        progressParams.gravity = Gravity.TOP | Gravity.END;
        progressParams.setMargins(0, ui.dp(12), ui.dp(16), 0);
        root.addView(progress, progressParams);

        setTab(tab);
        updateHeader();
    }

    private View buildHeader() {
        LinearLayout header = new LinearLayout(this);
        header.setOrientation(LinearLayout.VERTICAL);
        header.setPadding(ui.dp(20), ui.dp(10), ui.dp(16), ui.dp(0));

        LinearLayout top = ui.row();
        LinearLayout titles = new LinearLayout(this);
        titles.setOrientation(LinearLayout.VERTICAL);
        title = ui.title("知微纸单");
        subtitle = ui.text("A4 纸单 · 华为云打印", 12, ui.onSurfaceVariant, false);
        subtitle.setPadding(0, ui.dp(3), 0, 0);
        titles.addView(title);
        titles.addView(subtitle);
        top.addView(titles, new LinearLayout.LayoutParams(0,
                ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        refresh = ui.icon(R.drawable.ic_refresh, "重新扫描纸单目录");
        settings = ui.icon(R.drawable.ic_settings, "设置与诊断");
        refresh.setOnClickListener(view -> {
            if (!scanning) {
                scan(true);
            }
        });
        settings.setOnClickListener(view -> showSettings());
        top.addView(refresh);
        top.addView(settings);
        header.addView(top);

        status = ui.text("正在扫描…", 12, ui.onSurfaceVariant, false);
        status.setPadding(ui.dp(2), ui.dp(4), 0, ui.dp(14));
        status.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        header.addView(status);

        header.addView(buildHero());
        return header;
    }

    private View buildHero() {
        hero = new LinearLayout(this);
        hero.setOrientation(LinearLayout.VERTICAL);
        hero.setPadding(ui.dp(18), ui.dp(15), ui.dp(16), ui.dp(15));
        hero.setBackground(ui.rounded(ui.primaryContainer, M3.RADIUS_L));

        LinearLayout line = ui.row();
        heroLabel = ui.text("待打印", 12, ui.onPrimaryContainer, true);
        heroCount = ui.text("0", 38, ui.onPrimaryContainer, true);
        heroCount.setPadding(ui.dp(10), 0, 0, 0);
        heroCount.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        line.addView(heroLabel);
        line.addView(heroCount);
        line.addView(new Space(this), new LinearLayout.LayoutParams(0, 1, 1f));

        heroButton = ui.textButton("全部打印");
        heroButton.setTextColor(ui.onPrimary);
        heroButton.setBackground(ui.ripple(ui.primary, 26, ui.onPrimary));
        heroButton.setOnClickListener(view -> printAllUnprinted());
        line.addView(heroButton);
        hero.addView(line);

        heroHint = ui.text("按出单顺序，一份一份进入预览", 12,
                ui.onPrimaryContainer, false);
        heroHint.setPadding(0, ui.dp(3), 0, 0);
        hero.addView(heroHint);

        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        params.setMargins(0, 0, 0, ui.dp(14));
        hero.setLayoutParams(params);
        return hero;
    }

    private LinearLayout buildNotice() {
        LinearLayout bar = new LinearLayout(this);
        bar.setOrientation(LinearLayout.HORIZONTAL);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        bar.setPadding(ui.dp(14), ui.dp(10), ui.dp(10), ui.dp(10));
        bar.setBackground(ui.rounded(ui.warningContainer, M3.RADIUS_M));
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        params.setMargins(ui.dp(20), 0, ui.dp(20), ui.dp(12));
        bar.setLayoutParams(params);
        noticeIcon = ui.icon(R.drawable.ic_warning, "");
        noticeIcon.setImageTintList(android.content.res.ColorStateList.valueOf(
                ui.onWarningContainer));
        noticeIcon.setBackground(null);
        noticeIcon.setClickable(false);
        noticeIcon.setFocusable(false);
        noticeIcon.setPadding(0, 0, ui.dp(10), 0);
        bar.addView(noticeIcon);
        noticeText = ui.text("", 12, ui.onWarningContainer, false);
        noticeText.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        bar.addView(noticeText, new LinearLayout.LayoutParams(0,
                ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        noticeAction = ui.textButton("处理");
        noticeAction.setTextColor(ui.onWarningContainer);
        noticeAction.setOnClickListener(view -> {
            if (storageError != null) {
                openStorageSettings();
            } else if (!localRoot) {
                checkRootNow();
            } else if (recordError != null) {
                scan(true);
            }
        });
        bar.addView(noticeAction);
        bar.setVisibility(View.GONE);
        return bar;
    }

    private View buildTabs() {
        LinearLayout wrap = new LinearLayout(this);
        wrap.setPadding(ui.dp(20), 0, ui.dp(20), ui.dp(10));
        LinearLayout tabs = new LinearLayout(this);
        tabs.setOrientation(LinearLayout.HORIZONTAL);
        tabs.setPadding(ui.dp(4), ui.dp(4), ui.dp(4), ui.dp(4));
        tabs.setBackground(ui.rounded(ui.surfaceContainer, M3.RADIUS_M));
        tabUnprinted = tabView("未打印");
        tabPrinted = tabView("已打印");
        tabUnprinted.setOnClickListener(view -> setTab(TAB_UNPRINTED));
        tabPrinted.setOnClickListener(view -> setTab(TAB_PRINTED));
        tabs.addView(tabUnprinted, new LinearLayout.LayoutParams(0,
                ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        tabs.addView(tabPrinted, new LinearLayout.LayoutParams(0,
                ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        wrap.addView(tabs, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        return wrap;
    }

    private TextView tabView(String text) {
        TextView view = ui.text(text, 14, ui.onSurfaceVariant, true);
        view.setGravity(Gravity.CENTER);
        view.setMinHeight(ui.dp(48));
        view.setMinimumHeight(ui.dp(48));
        view.setClickable(true);
        view.setFocusable(true);
        view.setDefaultFocusHighlightEnabled(true);
        return view;
    }

    private LinearLayout buildEmpty() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setGravity(Gravity.CENTER);
        box.setPadding(ui.dp(32), ui.dp(36), ui.dp(32), ui.dp(36));
        emptyIcon = new ImageView(this);
        emptyIcon.setImageResource(R.drawable.ic_document);
        emptyIcon.setImageTintList(android.content.res.ColorStateList.valueOf(ui.outline));
        emptyIcon.setScaleType(ImageView.ScaleType.CENTER);
        emptyIcon.setAlpha(0.75f);
        box.addView(emptyIcon, new LinearLayout.LayoutParams(ui.dp(56), ui.dp(56)));
        emptyTitle = ui.text("还没有纸单", 20, ui.onSurface, true);
        emptyTitle.setGravity(Gravity.CENTER);
        emptyTitle.setPadding(0, ui.dp(14), 0, 0);
        box.addView(emptyTitle);
        emptyBody = ui.text("知微推送后，PDF 会出现在 Download/知微纸单。", 13,
                ui.onSurfaceVariant, false);
        emptyBody.setGravity(Gravity.CENTER);
        emptyBody.setPadding(ui.dp(8), ui.dp(8), ui.dp(8), 0);
        box.addView(emptyBody);
        emptyAction = ui.button("重新扫描", false);
        LinearLayout.LayoutParams actionParams = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        actionParams.setMargins(0, ui.dp(18), 0, 0);
        emptyAction.setOnClickListener(view -> scan(true));
        box.addView(emptyAction, actionParams);
        return box;
    }

    private LinearLayout buildBottom() {
        LinearLayout bar = new LinearLayout(this);
        bar.setOrientation(LinearLayout.HORIZONTAL);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        bar.setPadding(ui.dp(16), ui.dp(10), ui.dp(16), ui.dp(12));
        bar.setBackgroundColor(ui.surface);

        View hairline = new View(this);
        hairline.setBackgroundColor(ui.outlineVariant);
        // 用外层包一条发丝线，保持底部操作区与列表的分层。
        LinearLayout outer = new LinearLayout(this);
        outer.setOrientation(LinearLayout.VERTICAL);
        outer.addView(hairline, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ui.dp(1)));
        outer.addView(bar);

        LinearLayout left = new LinearLayout(this);
        left.setOrientation(LinearLayout.VERTICAL);
        selection = ui.text("未选择", 12, ui.onSurfaceVariant, false);
        selectAll = ui.textButton("全选未打印");
        selectAll.setPadding(0, 0, 0, 0);
        selectAll.setGravity(Gravity.START | Gravity.CENTER_VERTICAL);
        selectAll.setOnClickListener(view -> toggleSelectAll());
        left.addView(selection);
        left.addView(selectAll);
        bar.addView(left, new LinearLayout.LayoutParams(0,
                ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        markSelected = ui.textButton("标记已打印");
        markSelected.setContentDescription("把所选纸单标记为已打印，不会出纸");
        markSelected.setOnClickListener(view -> confirmMarkSelected());
        bar.addView(markSelected);

        print = ui.button("打印", true);
        print.setMinWidth(ui.dp(118));
        print.setOnClickListener(view -> printSelected());
        bar.addView(print);

        // 外层需要作为 bottom 字段；这里返回 outer 的引用通过包装类型解决。
        // 简化：让 bottom 指向 bar，外层仅用于视觉，不影响布局逻辑。
        bottomOuter = outer;
        return outer;
    }

    private LinearLayout bottomOuter;

    // ------------------------------------------------------------------ 扫描

    private void scan(boolean loud) {
        if (!PaperStore.storageAllowed(this)) {
            storageError = "需要「所有文件访问」才能读取 Download/知微纸单";
            updateHeader();
            if (loud) {
                openStorageSettings();
            }
            return;
        }
        storageError = null;
        final int ticket = ++generation;
        scanning = true;
        progress.setVisibility(View.VISIBLE);
        if (snapshot == null) {
            emptyTitle.setText("正在扫描…");
            emptyBody.setText("读取纸单目录与华为打印记录。");
        }
        io.execute(() -> {
            String error = null;
            List<PrintRecords.Record> loaded = null;
            boolean rootOk = RootShell.available(this);
            if (rootOk) {
                try {
                    loaded = PrintRecords.read(this,
                            System.currentTimeMillis() - 180L * 86400_000L);
                } catch (Exception e) {
                    error = e.getMessage() == null ? e.toString() : e.getMessage();
                }
            }
            PaperStore.Snapshot next = null;
            try {
                next = PaperStore.scan(this, loaded);
            } catch (Exception e) {
                error = e.getMessage() == null ? e.toString() : e.getMessage();
            }
            final String finalError = error;
            final List<PrintRecords.Record> finalRecords = loaded;
            final boolean finalRoot = rootOk;
            final PaperStore.Snapshot finalNext = next;
            main.post(() -> {
                if (ticket != generation || isFinishing()) {
                    return;
                }
                scanning = false;
                progress.setVisibility(View.GONE);
                localRoot = finalRoot;
                records = finalRecords;
                recordError = finalError;
                if (finalNext != null) {
                    snapshot = finalNext;
                    pruneSelection();
                }
                if (loud && finalError != null) {
                    toast(finalError);
                }
                updateHeader();
                refreshList();
            });
        });
    }

    private void tryGrantStorage() {
        storageError = "正在请求「所有文件访问」…";
        updateHeader();
        io.execute(() -> {
            boolean granted = false;
            try {
                if (RootShell.available(this)) {
                    String pkg = getPackageName();
                    RootShell.run("appops set " + pkg + " MANAGE_EXTERNAL_STORAGE allow; "
                            + "appops set " + pkg + " READ_EXTERNAL_STORAGE allow; "
                            + "appops set " + pkg + " WRITE_EXTERNAL_STORAGE allow; true", 6);
                    Thread.sleep(250);
                    granted = PaperStore.storageAllowed(this);
                }
            } catch (Exception ignored) {
                granted = false;
            }
            final boolean ok = granted;
            main.post(() -> {
                if (ok) {
                    storageError = null;
                    scan(true);
                } else {
                    storageError = "需要「所有文件访问」才能读取 Download/知微纸单";
                    updateHeader();
                }
            });
        });
    }

    private void checkRootNow() {
        toast("正在检查 root…");
        io.execute(() -> {
            boolean ok = RootShell.available(this, true);
            main.post(() -> {
                localRoot = ok;
                if (ok) {
                    toast("root 已就绪，重新核对打印记录");
                    scan(true);
                } else {
                    toast("没有拿到 root；仍可打印，但出纸状态只能手动标记");
                    updateHeader();
                }
            });
        });
    }

    private void pruneSelection() {
        Set<String> names = new HashSet<>();
        if (snapshot != null) {
            for (Paper paper : snapshot.unprinted) {
                names.add(paper.name);
            }
        }
        selected.retainAll(names);
    }

    private void updateHeader() {
        if (snapshot == null) {
            status.setText(storageError != null ? storageError : "正在扫描…");
        } else {
            String root = localRoot ? "root 已就绪" : "无 root";
            status.setText(String.format(Locale.CHINA, "Download/%s · %s · %s",
                    PaperStore.DIR_NAME, root,
                    "扫描于 " + clock.format(new Date())));
            status.setTextColor(ui.onSurfaceVariant);
        }

        int unprintedCount = snapshot == null ? 0 : snapshot.unprinted.size();
        int printedCount = snapshot == null ? 0 : snapshot.printed.size();
        tabUnprinted.setText("未打印 · " + unprintedCount);
        tabPrinted.setText("已打印 · " + printedCount);
        tabUnprinted.setContentDescription("未打印，共 " + unprintedCount + " 份");
        tabPrinted.setContentDescription("已打印，共 " + printedCount + " 份");

        heroCount.setText(String.valueOf(unprintedCount));
        if (unprintedCount > 0) {
            heroLabel.setText("待打印");
            heroHint.setText(snapshot.unprinted.get(0).timeLabel()
                    + " 最早 · 按出单顺序逐份进入预览");
            heroButton.setEnabled(true);
            heroButton.setAlpha(1f);
            heroButton.setText("全部打印");
            hero.setBackground(ui.rounded(ui.primaryContainer, M3.RADIUS_L));
            heroLabel.setTextColor(ui.onPrimaryContainer);
            heroCount.setTextColor(ui.onPrimaryContainer);
            heroHint.setTextColor(ui.onPrimaryContainer);
            heroButton.setTextColor(ui.onPrimary);
            heroButton.setBackground(ui.ripple(ui.primary, 26, ui.onPrimary));
        } else if (snapshot != null) {
            heroLabel.setText("状态");
            heroHint.setText("目录里的纸单都已打印。重新渲染的单会自动回到未打印。");
            heroButton.setText("扫描");
            hero.setBackground(ui.rounded(ui.successContainer, M3.RADIUS_L));
            heroLabel.setTextColor(ui.onSuccessContainer);
            heroCount.setTextColor(ui.onSuccessContainer);
            heroHint.setTextColor(ui.onSuccessContainer);
            heroButton.setTextColor(ui.onSuccessContainer);
            heroButton.setBackground(ui.ripple(ui.success, 26, ui.onSuccessContainer));
        }

        boolean showNotice = storageError != null || !localRoot || recordError != null
                || !huaweiInstalled();
        if (!showNotice) {
            notice.setVisibility(View.GONE);
        } else {
            notice.setVisibility(View.VISIBLE);
            if (storageError != null) {
                notice.setBackground(ui.rounded(ui.warningContainer, M3.RADIUS_M));
                noticeText.setTextColor(ui.onWarningContainer);
                noticeIcon.setImageTintList(android.content.res.ColorStateList.valueOf(
                        ui.onWarningContainer));
                noticeText.setText(storageError);
                noticeAction.setText("授予");
                noticeAction.setTextColor(ui.onWarningContainer);
                noticeAction.setVisibility(View.VISIBLE);
            } else if (!huaweiInstalled()) {
                notice.setBackground(ui.rounded(ui.errorContainer, M3.RADIUS_M));
                noticeText.setTextColor(ui.onErrorContainer);
                noticeIcon.setImageTintList(android.content.res.ColorStateList.valueOf(
                        ui.onErrorContainer));
                noticeText.setText("没有找到华为智慧生活 17+，无法打开打印预览");
                noticeAction.setVisibility(View.GONE);
            } else if (!localRoot) {
                notice.setBackground(ui.rounded(ui.warningContainer, M3.RADIUS_M));
                noticeText.setTextColor(ui.onWarningContainer);
                noticeIcon.setImageTintList(android.content.res.ColorStateList.valueOf(
                        ui.onWarningContainer));
                noticeText.setText("没有 root：请在 root 管理器里允许「知微打印」，"
                        + "否则出纸记录只能手动核对；打印仍可用");
                noticeAction.setText("检查");
                noticeAction.setTextColor(ui.onWarningContainer);
                noticeAction.setVisibility(View.VISIBLE);
            } else if (recordError != null) {
                notice.setBackground(ui.rounded(ui.warningContainer, M3.RADIUS_M));
                noticeText.setTextColor(ui.onWarningContainer);
                noticeIcon.setImageTintList(android.content.res.ColorStateList.valueOf(
                        ui.onWarningContainer));
                noticeText.setText("打印记录读取失败：" + recordError);
                noticeAction.setText("重试");
                noticeAction.setTextColor(ui.onWarningContainer);
                noticeAction.setVisibility(View.VISIBLE);
            }
        }

        if (bottomOuter != null) {
            bottomOuter.setVisibility(tab == TAB_UNPRINTED ? View.VISIBLE : View.GONE);
        }
        updateSelection();
    }

    private void setTab(int next) {
        tab = next;
        tabUnprinted.setSelected(tab == TAB_UNPRINTED);
        tabPrinted.setSelected(tab == TAB_PRINTED);
        tabUnprinted.setBackground(tab == TAB_UNPRINTED
                ? ui.rounded(ui.surface, M3.RADIUS_S) : null);
        tabPrinted.setBackground(tab == TAB_PRINTED
                ? ui.rounded(ui.surface, M3.RADIUS_S) : null);
        tabUnprinted.setTextColor(tab == TAB_UNPRINTED ? ui.onSurface : ui.onSurfaceVariant);
        tabPrinted.setTextColor(tab == TAB_PRINTED ? ui.onSurface : ui.onSurfaceVariant);
        tabUnprinted.setElevation(tab == TAB_UNPRINTED ? ui.dp(1) : 0);
        tabPrinted.setElevation(tab == TAB_PRINTED ? ui.dp(1) : 0);
        updateHeader();
        refreshList();
    }

    private void refreshList() {
        if (snapshot == null) {
            visible = new ArrayList<>();
        } else {
            visible = new ArrayList<>(tab == TAB_PRINTED
                    ? snapshot.printed : snapshot.unprinted);
        }
        adapter.notifyDataSetChanged();
        if (visible.isEmpty()) {
            if (tab == TAB_PRINTED) {
                emptyTitle.setText("还没有已打印的纸单");
                emptyBody.setText("在华为预览里点「开始打印」后，这里才会出现已打印记录。");
                emptyAction.setVisibility(View.GONE);
            } else if (snapshot == null) {
                emptyTitle.setText("正在扫描…");
                emptyBody.setText("读取纸单目录与华为打印记录。");
                emptyAction.setVisibility(View.GONE);
            } else {
                emptyTitle.setText("没有待打印的纸单");
                emptyBody.setText("重新渲染同一单会生成新的修改时间，自动回到这里。");
                emptyAction.setVisibility(View.VISIBLE);
            }
        }
        updateSelection();
    }

    private void updateSelection() {
        int count = selected.size();
        selection.setText(count == 0 ? "未选择" : "已选 " + count + " 份");
        boolean enabled = count > 0 && queue == null;
        print.setEnabled(enabled);
        print.setAlpha(enabled ? 1f : 0.38f);
        print.setText(count > 1 ? "打印 " + count + " 份" : "打印");
        if (markSelected != null) {
            markSelected.setEnabled(enabled);
            markSelected.setAlpha(enabled ? 1f : 0.38f);
            markSelected.setVisibility(tab == TAB_UNPRINTED ? View.VISIBLE : View.GONE);
        }
        selectAll.setVisibility(tab == TAB_UNPRINTED && snapshot != null
                && !snapshot.unprinted.isEmpty() ? View.VISIBLE : View.GONE);
        selectAll.setText(allSelected() ? "取消全选" : "全选未打印");
    }

    private boolean allSelected() {
        return snapshot != null && !snapshot.unprinted.isEmpty()
                && selected.size() == snapshot.unprinted.size();
    }

    private void toggleSelectAll() {
        if (snapshot == null) {
            return;
        }
        if (allSelected()) {
            selected.clear();
        } else {
            selected.clear();
            for (Paper paper : snapshot.unprinted) {
                selected.add(paper.name);
            }
        }
        adapter.notifyDataSetChanged();
        updateSelection();
    }

    // ------------------------------------------------------------------ 打印

    private void confirmMarkSelected() {
        if (snapshot == null || selected.isEmpty() || queue != null) {
            return;
        }
        List<Paper> chosen = new ArrayList<>();
        for (Paper paper : snapshot.unprinted) {
            if (selected.contains(paper.name)) {
                chosen.add(paper);
            }
        }
        if (chosen.isEmpty()) {
            toast("所选纸单已不在未打印列表里");
            scan(true);
            return;
        }
        LinearLayout body = new LinearLayout(this);
        body.setOrientation(LinearLayout.VERTICAL);
        body.setPadding(ui.dp(22), ui.dp(4), ui.dp(22), ui.dp(8));
        body.addView(ui.text("标记所选为已打印？", 20, ui.onSurface, true));
        TextView detail = ui.text("共 " + chosen.size() + " 份。只改状态，不会出纸；"
                + "知微之后才会按保留天数清理这些文件。", 14, ui.onSurfaceVariant, false);
        detail.setPadding(0, ui.dp(10), 0, 0);
        body.addView(detail);
        Sheet sheet = sheet("手动标记", body);
        LinearLayout actions = new LinearLayout(this);
        actions.setOrientation(LinearLayout.VERTICAL);
        TextView confirm = ui.button("标记 " + chosen.size() + " 份为已打印", true);
        confirm.setOnClickListener(view -> {
            sheet.dismiss();
            io.execute(() -> {
                try {
                    PaperStore.markAll(this, chosen, true, "manual");
                    main.post(() -> {
                        toast("已标记 " + chosen.size() + " 份为已打印");
                        selected.clear();
                        scan(true);
                    });
                } catch (Exception error) {
                    main.post(() -> toast("状态写不进去：" + error.getMessage()));
                }
            });
        });
        TextView cancel = ui.textButton("取消");
        cancel.setOnClickListener(view -> sheet.dismiss());
        actions.addView(confirm);
        actions.addView(cancel);
        sheet.actions.addView(actions);
        sheet.show();
    }

    private void printAllUnprinted() {
        if (snapshot == null || snapshot.unprinted.isEmpty()) {
            scan(true);
            return;
        }
        selected.clear();
        for (Paper paper : snapshot.unprinted) {
            selected.add(paper.name);
        }
        adapter.notifyDataSetChanged();
        updateSelection();
        printSelected();
    }

    private void printSelected() {
        if (snapshot == null || selected.isEmpty() || queue != null) {
            return;
        }
        List<Paper> chosen = new ArrayList<>();
        for (Paper paper : snapshot.unprinted) {
            if (selected.contains(paper.name)) {
                chosen.add(paper);
            }
        }
        if (chosen.isEmpty()) {
            toast("所选纸单已不在未打印列表里");
            scan(true);
            return;
        }
        if (!huaweiInstalled()) {
            toast("没有找到华为智慧生活，无法打开打印机");
            return;
        }
        queue = chosen;
        queueIndex = 0;
        selected.clear();
        adapter.notifyDataSetChanged();
        updateSelection();
        launchNext();
    }

    private void launchNext() {
        if (queue == null || launching) {
            return;
        }
        if (queueIndex >= queue.size()) {
            finishQueue("全部处理完了");
            return;
        }
        current = queue.get(queueIndex);
        launching = true;
        verifying = false;
        updateQueueStatus();
        io.execute(() -> {
            Exception error = null;
            try {
                if (!current.file.isFile()
                        || current.file.lastModified() != current.mtime
                        || current.file.length() != current.size) {
                    throw new IllegalStateException("文件在打开前变了，已重新扫描");
                }
                PaperStore.pin(this, current);
            } catch (Exception e) {
                error = e;
            }
            final Exception finalError = error;
            main.post(() -> {
                launching = false;
                if (finalError != null) {
                    stopQueue("无法准备打印", finalError.getMessage());
                    return;
                }
                openPreview(current);
            });
        });
    }

    private void openPreview(Paper paper) {
        Uri uri = PaperProvider.uriFor(paper);
        try {
            // 先自己读一次，确认 provider + 文件都在；再去拉起华为。
            try (java.io.InputStream ignored = getContentResolver().openInputStream(uri)) {
                if (ignored == null) {
                    throw new IllegalStateException("纸单内容打不开");
                }
            }
            grantUriPermission(HUAWEI_PKG, uri, Intent.FLAG_GRANT_READ_URI_PERMISSION);
            Intent intent = new Intent(Intent.ACTION_VIEW);
            intent.setClassName(HUAWEI_PKG, HUAWEI_ACTIVITY);
            intent.setDataAndType(uri, "application/pdf");
            intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
            intent.setClipData(ClipData.newRawUri(paper.name, uri));
            intent.putExtra(Intent.EXTRA_TITLE, paper.name);
            waitingForPreview = true;
            startActivityForResult(intent, REQ_PRINT);
        } catch (ActivityNotFoundException error) {
            waitingForPreview = false;
            stopQueue("打不开华为打印预览",
                    "请确认智慧生活 17+ 已安装，且 PrinterLauncherActivity 可用");
        } catch (Exception error) {
            waitingForPreview = false;
            stopQueue("纸单打不开", error.getMessage());
        }
    }

    private void verifyCurrent() {
        if (current == null || queue == null) {
            finishQueue(null);
            return;
        }
        if (verifying) {
            return;
        }
        verifying = true;
        final int ticket = ++verifyGeneration;
        status.setText("正在核对 cv81 出纸记录 · " + (queueIndex + 1) + "/" + queue.size());
        updateQueueStatus();
        io.execute(() -> {
            String lastError = null;
            int failures = 0;
            for (int attempt = 0; attempt < 20; attempt++) {
                if (ticket != verifyGeneration || isFinishing()) {
                    return;
                }
                try {
                    List<PrintRecords.Record> latest = PrintRecords.read(this,
                            current.mtime - 10L * 60_000L);
                    PrintRecords.Record match =
                            PrintRecords.find(latest, current.name, current.mtime);
                    if (match != null) {
                        markPrintedAndAdvance(current, match.time);
                        return;
                    }
                    lastError = null;
                    failures = 0;
                } catch (Exception error) {
                    failures++;
                    lastError = error.getMessage() == null
                            ? error.toString() : error.getMessage();
                    if (failures >= 2) {
                        break;
                    }
                }
                try {
                    Thread.sleep(750);
                } catch (InterruptedException interrupted) {
                    Thread.currentThread().interrupt();
                    return;
                }
            }
            final String reason = lastError == null
                    ? "cv81.db 里还没有这份文件的出纸记录" : lastError;
            main.post(() -> {
                if (ticket != verifyGeneration || isFinishing()) {
                    return;
                }
                verifying = false;
                showUnconfirmed(reason);
            });
        });
    }

    private void markPrintedAndAdvance(Paper paper, long printedAt) {
        try {
            PaperStore.mark(this, paper, true, "cv81");
            PaperStore.unpin(this, paper);
        } catch (Exception error) {
            main.post(() -> {
                verifying = false;
                toast("已出纸，但打印状态写不进去：" + error.getMessage());
                showUnconfirmed("出纸记录已找到，但状态文件写不进去");
            });
            return;
        }
        paper.printed = true;
        paper.printedAt = printedAt;
        paper.source = "cv81";
        main.post(() -> {
            verifying = false;
            toast("已核对出纸 · " + paper.title());
            applyPrintedToSnapshot(paper);
            queueIndex++;
            current = null;
            if (queue != null && queueIndex < queue.size()) {
                main.postDelayed(this::launchNext, 380);
            } else {
                finishQueue("全部处理完了");
            }
        });
    }

    private void showUnconfirmed(String reason) {
        if (queue != null && current != null) {
            status.setText(String.format(Locale.CHINA, "未确认 · 第 %d/%d 份 · %s",
                    queueIndex + 1, queue.size(), current.order));
        }
        refreshList();
        LinearLayout body = new LinearLayout(this);
        body.setOrientation(LinearLayout.VERTICAL);
        body.setPadding(ui.dp(22), ui.dp(4), ui.dp(22), ui.dp(8));

        TextView message = ui.text("没有核对到出纸记录", 20, ui.onSurface, true);
        body.addView(message);
        TextView detail = ui.text(reason + "\n\n这份仍保持未打印。可以再等一会儿重新核对，"
                + "或手动标记；继续下一份不会改变它的状态。", 14, ui.onSurfaceVariant, false);
        detail.setPadding(0, ui.dp(10), 0, 0);
        body.addView(detail);

        Sheet sheet = sheet("出纸未确认", body);
        LinearLayout actions = new LinearLayout(this);
        actions.setOrientation(LinearLayout.VERTICAL);
        TextView retry = ui.button("重新核对", false);
        retry.setOnClickListener(view -> {
            sheet.dismiss();
            verifyCurrent();
        });
        TextView manual = ui.button("标记已打印并继续", true);
        manual.setOnClickListener(view -> {
            sheet.dismiss();
            Paper paper = current;
            if (paper == null) {
                return;
            }
            io.execute(() -> {
                try {
                    PaperStore.mark(this, paper, true, "manual");
                    PaperStore.unpin(this, paper);
                    paper.printed = true;
                    paper.printedAt = System.currentTimeMillis();
                    paper.source = "manual";
                    main.post(() -> {
                        verifying = false;
                        toast("已手动标记已打印");
                        queueIndex++;
                        current = null;
                        if (queue != null && queueIndex < queue.size()) {
                            launchNext();
                        } else {
                            finishQueue("全部处理完了");
                        }
                    });
                } catch (Exception error) {
                    main.post(() -> toast("状态写不进去：" + error.getMessage()));
                }
            });
        });
        TextView skip = ui.textButton("继续下一份（保持未打印）");
        skip.setOnClickListener(view -> {
            sheet.dismiss();
            Paper paper = current;
            if (paper != null) {
                PaperStore.unpin(this, paper);
            }
            verifying = false;
            queueIndex++;
            current = null;
            if (queue != null && queueIndex < queue.size()) {
                launchNext();
            } else {
                finishQueue("队列结束，未确认的仍为未打印");
            }
        });
        TextView stop = ui.textButton("结束本次队列");
        stop.setOnClickListener(view -> {
            sheet.dismiss();
            stopQueue(null, null);
        });
        actions.addView(retry);
        actions.addView(manual);
        actions.addView(skip);
        actions.addView(stop);
        sheet.actions.addView(actions);
        sheet.show();
    }

    private void confirmStopQueue() {
        LinearLayout body = new LinearLayout(this);
        body.setOrientation(LinearLayout.VERTICAL);
        body.setPadding(ui.dp(22), ui.dp(4), ui.dp(22), ui.dp(8));
        body.addView(ui.text("结束本次打印队列？", 20, ui.onSurface, true));
        TextView detail = ui.text("已经核对出纸的会保留已打印；当前这份如果没确认，仍为未打印。",
                14, ui.onSurfaceVariant, false);
        detail.setPadding(0, ui.dp(10), 0, 0);
        body.addView(detail);
        Sheet sheet = sheet("打印队列", body);
        LinearLayout actions = new LinearLayout(this);
        actions.setOrientation(LinearLayout.VERTICAL);
        TextView stop = ui.button("结束队列", true);
        stop.setOnClickListener(view -> {
            sheet.dismiss();
            stopQueue(null, null);
        });
        TextView cancel = ui.textButton("继续打印");
        cancel.setOnClickListener(view -> sheet.dismiss());
        actions.addView(stop);
        actions.addView(cancel);
        sheet.actions.addView(actions);
        sheet.show();
    }

    private void stopQueue(String title, String detail) {
        Paper paper = current;
        if (paper != null) {
            PaperStore.unpin(this, paper);
        }
        queue = null;
        queueIndex = 0;
        current = null;
        verifying = false;
        waitingForPreview = false;
        launching = false;
        verifyGeneration++;
        if (title != null) {
            toast(detail == null ? title : title + "：" + detail);
        }
        scan(true);
    }

    private void finishQueue(String message) {
        Paper paper = current;
        if (paper != null && paper.printed) {
            PaperStore.unpin(this, paper);
        }
        queue = null;
        queueIndex = 0;
        current = null;
        verifying = false;
        waitingForPreview = false;
        launching = false;
        verifyGeneration++;
        if (message != null) {
            toast(message);
        }
        scan(true);
    }

    private void applyPrintedToSnapshot(Paper paper) {
        if (snapshot == null) {
            return;
        }
        snapshot.unprinted.removeIf(item -> item.name.equals(paper.name));
        boolean exists = false;
        for (Paper item : snapshot.printed) {
            if (item.name.equals(paper.name)) {
                exists = true;
                break;
            }
        }
        if (!exists) {
            snapshot.printed.add(paper);
        }
        snapshot.printed.sort((left, right) -> Long.compare(right.mtime, left.mtime));
        updateHeader();
        refreshList();
    }

    private void updateQueueStatus() {
        if (queue == null || current == null) {
            return;
        }
        status.setText(String.format(Locale.CHINA, "第 %d/%d 份 · %s · 等待华为预览返回",
                queueIndex + 1, queue.size(), current.order));
    }

    // ------------------------------------------------------------------ 设置与纸单动作

    private void showSettings() {
        ScrollView scroll = new ScrollView(this);
        LinearLayout body = new LinearLayout(this);
        body.setOrientation(LinearLayout.VERTICAL);
        body.setPadding(ui.dp(22), ui.dp(4), ui.dp(22), ui.dp(10));
        body.setLayoutParams(new ScrollView.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        scroll.addView(body);
        scroll.setLayoutParams(new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                Math.min(ui.dp(430),
                        getResources().getDisplayMetrics().heightPixels / 2)));

        addSetting(body, "纸单目录", PaperStore.root().getAbsolutePath(),
                "文件访问", PaperStore.storageAllowed(this) ? "已授予" : "未授予",
                PaperStore.storageAllowed(this) ? null : "授予", () -> openStorageSettings());
        addSetting(body, "Root", RootShell.available(this) ? "已就绪" : "未就绪",
                "华为智慧生活", huaweiInstalled() ? "已安装" : "未找到",
                localRoot ? "重新检查" : "检查 root", this::checkRootNow);
        addSetting(body, "打印记录", recordError == null
                        ? (records == null ? "尚未读取" : "最近读取 " + records.size() + " 条")
                        : recordError,
                "版本", versionName(), null, null);
        TextView policy = ui.text("清理策略", 12, ui.onSurfaceVariant, true);
        policy.setPadding(0, ui.dp(18), 0, ui.dp(6));
        body.addView(policy);
        body.addView(ui.text("知微只删除 App 已核对出纸、且文件时间超过保留天数的纸单。"
                + "未打印或状态对不上的会一直保留。", 14, ui.onSurfaceVariant, false));

        TextView close = ui.button("完成", true);
        Sheet sheet = sheet("设置与诊断", scroll);
        close.setOnClickListener(view -> sheet.dismiss());
        LinearLayout actions = new LinearLayout(this);
        actions.setOrientation(LinearLayout.VERTICAL);
        actions.addView(close);
        sheet.actions.addView(actions);
        sheet.show();
    }

    private void addSetting(LinearLayout body, String title, String value,
                            String title2, String value2, String action, Runnable run) {
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.VERTICAL);
        row.setPadding(0, ui.dp(14), 0, ui.dp(10));
        body.addView(row);
        row.addView(ui.label(title));
        TextView text = ui.text(value, 14, ui.onSurface, false);
        text.setPadding(0, ui.dp(3), 0, 0);
        text.setTextIsSelectable(true);
        row.addView(text);
        if (title2 != null) {
            TextView second = ui.label(title2);
            second.setPadding(0, ui.dp(12), 0, 0);
            row.addView(second);
            TextView valueText = ui.text(value2, 14, ui.onSurface, false);
            valueText.setPadding(0, ui.dp(3), 0, 0);
            row.addView(valueText);
        }
        if (action != null && run != null) {
            TextView button = ui.textButton(action);
            button.setGravity(Gravity.START | Gravity.CENTER_VERTICAL);
            button.setPadding(0, ui.dp(8), 0, 0);
            button.setOnClickListener(view -> run.run());
            row.addView(button);
        }
        View line = new View(this);
        line.setBackgroundColor(ui.outlineVariant);
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ui.dp(1));
        params.setMargins(0, ui.dp(8), 0, 0);
        body.addView(line, params);
    }

    private void showPaperSheet(Paper paper) {
        LinearLayout body = new LinearLayout(this);
        body.setOrientation(LinearLayout.VERTICAL);
        body.setPadding(ui.dp(22), ui.dp(4), ui.dp(22), ui.dp(8));
        body.addView(ui.label(paper.kind.toUpperCase(Locale.ROOT)));
        body.addView(ui.text(paper.order, 22, ui.onSurface, true));
        TextView detail = ui.text(paper.subtitle() + "\n" + paper.statusLabel()
                + (paper.printedAt > 0 ? " · " + clock.format(new Date(paper.printedAt)) : ""),
                14, ui.onSurfaceVariant, false);
        detail.setPadding(0, ui.dp(8), 0, 0);
        body.addView(detail);
        Sheet sheet = sheet("纸单", body);
        LinearLayout actions = new LinearLayout(this);
        actions.setOrientation(LinearLayout.VERTICAL);
        if (paper.printed) {
            TextView reprint = ui.button("重新打印", true);
            reprint.setOnClickListener(view -> {
                sheet.dismiss();
                queue = new ArrayList<>();
                queue.add(paper);
                queueIndex = 0;
                launchNext();
            });
            TextView mark = ui.textButton("标记未打印");
            mark.setOnClickListener(view -> {
                sheet.dismiss();
                io.execute(() -> {
                    try {
                        PaperStore.mark(this, paper, false, "manual");
                        main.post(() -> {
                            toast("已标记未打印");
                            scan(true);
                        });
                    } catch (Exception error) {
                        main.post(() -> toast("状态写不进去：" + error.getMessage()));
                    }
                });
            });
            actions.addView(reprint);
            actions.addView(mark);
        } else {
            TextView printOne = ui.button("打印这一份", true);
            printOne.setOnClickListener(view -> {
                sheet.dismiss();
                queue = new ArrayList<>();
                queue.add(paper);
                queueIndex = 0;
                launchNext();
            });
            TextView mark = ui.textButton("标记已打印");
            mark.setOnClickListener(view -> {
                sheet.dismiss();
                io.execute(() -> {
                    try {
                        PaperStore.mark(this, paper, true, "manual");
                        main.post(() -> {
                            toast("已标记已打印");
                            scan(true);
                        });
                    } catch (Exception error) {
                        main.post(() -> toast("状态写不进去：" + error.getMessage()));
                    }
                });
            });
            actions.addView(printOne);
            actions.addView(mark);
        }
        TextView close = ui.textButton("关闭");
        close.setOnClickListener(view -> sheet.dismiss());
        actions.addView(close);
        sheet.actions.addView(actions);
        sheet.show();
    }

    private Sheet sheet(String title, View content) {
        Dialog dialog = new Dialog(this);
        dialog.requestWindowFeature(Window.FEATURE_NO_TITLE);
        LinearLayout surface = new LinearLayout(this);
        surface.setOrientation(LinearLayout.VERTICAL);
        surface.setPadding(0, ui.dp(10), 0, 0);
        surface.setBackground(roundTop(ui.surfaceLow));
        View handle = new View(this);
        handle.setBackground(ui.rounded(ui.outlineVariant, 2));
        LinearLayout.LayoutParams handleParams = new LinearLayout.LayoutParams(ui.dp(36), ui.dp(4));
        handleParams.gravity = Gravity.CENTER_HORIZONTAL;
        handleParams.setMargins(0, 0, 0, ui.dp(12));
        surface.addView(handle, handleParams);
        TextView heading = ui.text(title, 13, ui.onSurfaceVariant, true);
        heading.setPadding(ui.dp(22), 0, ui.dp(22), ui.dp(4));
        surface.addView(heading);
        surface.addView(content);
        LinearLayout actions = new LinearLayout(this);
        actions.setOrientation(LinearLayout.VERTICAL);
        actions.setPadding(ui.dp(22), ui.dp(6), ui.dp(22), ui.dp(14));
        surface.addView(actions);
        dialog.setContentView(surface);
        Window window = dialog.getWindow();
        if (window != null) {
            window.setBackgroundDrawableResource(android.R.color.transparent);
            window.setLayout(ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT);
            window.setGravity(Gravity.BOTTOM);
            window.addFlags(WindowManager.LayoutParams.FLAG_DIM_BEHIND);
            window.setDimAmount(0.48f);
            window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        }
        return new Sheet(dialog, actions);
    }

    private static final class Sheet {
        final Dialog dialog;
        final LinearLayout actions;

        Sheet(Dialog dialog, LinearLayout actions) {
            this.dialog = dialog;
            this.actions = actions;
        }

        void show() {
            dialog.show();
        }

        void dismiss() {
            dialog.dismiss();
        }
    }

    private GradientDrawable roundTop(int color) {
        GradientDrawable shape = new GradientDrawable();
        shape.setColor(color);
        float radius = ui.dp(28);
        shape.setCornerRadii(new float[]{radius, radius, radius, radius, 0, 0, 0, 0});
        return shape;
    }

    private void openStorageSettings() {
        if (Build.VERSION.SDK_INT >= 30) {
            try {
                Intent intent = new Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                        Uri.parse("package:" + getPackageName()));
                startActivityForResult(intent, REQ_STORAGE);
                return;
            } catch (Exception ignored) {
                // 有些 ROM 只认总列表。
            }
            try {
                startActivityForResult(new Intent(
                        Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION), REQ_STORAGE);
                return;
            } catch (Exception ignored) {
                // 落到应用详情。
            }
        } else {
            requestPermissions(new String[]{
                    Manifest.permission.READ_EXTERNAL_STORAGE,
                    Manifest.permission.WRITE_EXTERNAL_STORAGE
            }, REQ_LEGACY_STORAGE);
            return;
        }
        try {
            startActivity(new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                    Uri.parse("package:" + getPackageName())));
        } catch (Exception error) {
            toast("打不开系统设置，请手动授予文件访问");
        }
    }

    private boolean huaweiInstalled() {
        try {
            getPackageManager().getActivityInfo(
                    new ComponentName(HUAWEI_PKG, HUAWEI_ACTIVITY), 0);
            return true;
        } catch (Exception ignored) {
            try {
                getPackageManager().getPackageInfo(HUAWEI_PKG, 0);
                return true;
            } catch (Exception error) {
                return false;
            }
        }
    }

    private String versionName() {
        try {
            return getPackageManager().getPackageInfo(getPackageName(), 0).versionName;
        } catch (Exception ignored) {
            return "1.1.0";
        }
    }

    private void toast(String message) {
        if (message == null || message.isEmpty()) {
            return;
        }
        Toast.makeText(this, message, Toast.LENGTH_SHORT).show();
    }

    private static FrameLayout.LayoutParams match() {
        return new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT);
    }

    // ------------------------------------------------------------------ 列表

    private final class PaperAdapter extends BaseAdapter {
        @Override
        public int getCount() {
            return visible.size();
        }

        @Override
        public Paper getItem(int position) {
            return visible.get(position);
        }

        @Override
        public long getItemId(int position) {
            return visible.get(position).name.hashCode();
        }

        @Override
        public View getView(int position, View convertView, ViewGroup parent) {
            Holder holder;
            if (convertView == null) {
                LinearLayout wrap = new LinearLayout(MainActivity.this);
                wrap.setPadding(ui.dp(2), ui.dp(3), ui.dp(2), ui.dp(3));
                LinearLayout row = new LinearLayout(MainActivity.this);
                row.setOrientation(LinearLayout.HORIZONTAL);
                row.setGravity(Gravity.CENTER_VERTICAL);
                row.setPadding(ui.dp(13), ui.dp(12), ui.dp(12), ui.dp(12));
                row.setMinimumHeight(ui.dp(82));
                row.setFocusable(true);
                row.setClickable(true);
                wrap.addView(row, new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

                CheckBox check = new CheckBox(MainActivity.this);
                check.setClickable(false);
                check.setFocusable(false);
                check.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
                check.setButtonTintList(android.content.res.ColorStateList.valueOf(ui.primary));
                row.addView(check, new LinearLayout.LayoutParams(ui.dp(40), ui.dp(48)));

                LinearLayout column = new LinearLayout(MainActivity.this);
                column.setOrientation(LinearLayout.VERTICAL);
                column.setPadding(ui.dp(4), 0, ui.dp(8), 0);
                TextView name = ui.text("", 16, ui.onSurface, true);
                name.setMaxLines(2);
                name.setEllipsize(TextUtils.TruncateAt.END);
                TextView meta = ui.text("", 12, ui.onSurfaceVariant, false);
                meta.setPadding(0, ui.dp(3), 0, 0);
                LinearLayout badges = new LinearLayout(MainActivity.this);
                badges.setOrientation(LinearLayout.HORIZONTAL);
                badges.setPadding(0, ui.dp(7), 0, 0);
                TextView status = ui.badge("", ui.secondaryContainer, ui.onSecondaryContainer);
                badges.addView(status);
                column.addView(name);
                column.addView(meta);
                column.addView(badges);
                row.addView(column, new LinearLayout.LayoutParams(0,
                        ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

                TextView right = ui.text("", 11, ui.onSurfaceVariant, true);
                right.setGravity(Gravity.END);
                row.addView(right);

                ImageView more = new ImageView(MainActivity.this);
                more.setImageResource(R.drawable.ic_more);
                more.setImageTintList(android.content.res.ColorStateList.valueOf(
                        ui.onSurfaceVariant));
                more.setScaleType(ImageView.ScaleType.CENTER);
                more.setContentDescription("纸单操作");
                more.setClickable(true);
                more.setFocusable(true);
                more.setMinimumWidth(ui.dp(40));
                more.setMinimumHeight(ui.dp(48));
                more.setPadding(ui.dp(8), ui.dp(12), 0, ui.dp(12));
                more.setBackground(ui.ripple(Color.TRANSPARENT, 20, ui.onSurface));
                row.addView(more, new LinearLayout.LayoutParams(ui.dp(40), ui.dp(48)));

                holder = new Holder(row, check, name, meta, status, right, more);
                wrap.setTag(holder);
                convertView = wrap;
            } else {
                holder = (Holder) convertView.getTag();
            }

            Paper paper = visible.get(position);
            boolean isSelected = selected.contains(paper.name);
            holder.name.setText(paper.title());
            holder.meta.setText(paper.subtitle());
            holder.check.setVisibility(tab == TAB_UNPRINTED ? View.VISIBLE : View.GONE);
            holder.check.setChecked(isSelected);
            holder.status.setText(paper.printed ? "已打印" : "未打印");
            holder.status.setBackground(ui.rounded(
                    paper.printed ? ui.successContainer : ui.secondaryContainer,
                    M3.RADIUS_S));
            holder.status.setTextColor(paper.printed ? ui.onSuccessContainer
                    : ui.onSecondaryContainer);
            if (paper.printed) {
                holder.right.setText(paper.printedAt > 0
                        ? clock.format(new Date(paper.printedAt)) : paper.timeLabel());
                holder.right.setTextColor(ui.success);
            } else if (isSelected) {
                holder.right.setText("已选");
                holder.right.setTextColor(ui.primary);
            } else {
                holder.right.setText("待打印");
                holder.right.setTextColor(ui.onSurfaceVariant);
            }
            holder.row.setBackground(isSelected && tab == TAB_UNPRINTED
                    ? ui.stroked(ui.primaryContainer, M3.RADIUS_L, ui.primary, 1.5f)
                    : ui.rounded(ui.surfaceLow, M3.RADIUS_L));
            holder.row.setContentDescription(paper.spoken()
                    + (tab == TAB_UNPRINTED ? (isSelected ? "，已选择" : "，未选择") : ""));
            holder.row.setOnClickListener(view -> {
                if (tab == TAB_PRINTED) {
                    showPaperSheet(paper);
                } else {
                    if (selected.contains(paper.name)) {
                        selected.remove(paper.name);
                    } else {
                        selected.add(paper.name);
                    }
                    notifyDataSetChanged();
                    updateSelection();
                }
            });
            holder.row.setOnLongClickListener(view -> {
                showPaperSheet(paper);
                return true;
            });
            holder.more.setOnClickListener(view -> showPaperSheet(paper));
            holder.row.setAccessibilityDelegate(new View.AccessibilityDelegate() {
                @Override
                public void onInitializeAccessibilityNodeInfo(View host, AccessibilityNodeInfo info) {
                    super.onInitializeAccessibilityNodeInfo(host, info);
                    if (tab == TAB_UNPRINTED) {
                        info.setCheckable(true);
                        info.setChecked(selected.contains(paper.name));
                        info.setClassName(CheckBox.class.getName());
                    }
                }
            });
            return convertView;
        }

        private final class Holder {
            final LinearLayout row;
            final CheckBox check;
            final TextView name;
            final TextView meta;
            final TextView status;
            final TextView right;
            final ImageView more;

            Holder(LinearLayout row, CheckBox check, TextView name,
                   TextView meta, TextView status, TextView right, ImageView more) {
                this.row = row;
                this.check = check;
                this.name = name;
                this.meta = meta;
                this.status = status;
                this.right = right;
                this.more = more;
            }
        }
    }
}
