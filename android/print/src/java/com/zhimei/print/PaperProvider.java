package com.zhimei.print;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;

import java.io.File;
import java.io.FileNotFoundException;
import java.util.List;

/**
 * 只读 ContentProvider：把 知微纸单 下的一份 PDF 以 content:// 交给华为打印预览。
 * 路径只允许 `<月目录>/<文件名>` 两层，规范化后必须仍在纸单根目录内。
 */
public final class PaperProvider extends ContentProvider {
    static final String AUTHORITY = "com.zhimei.print.paper";
    private static final String[] COLUMNS = {
            OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE
    };

    static Uri uriFor(Paper paper) {
        return new Uri.Builder()
                .scheme("content")
                .authority(AUTHORITY)
                .appendPath("paper")
                .appendPath(paper.month)
                .appendPath(paper.name)
                .build();
    }

    @Override
    public boolean onCreate() {
        return true;
    }

    @Override
    public String getType(Uri uri) {
        return "application/pdf";
    }

    @Override
    public Cursor query(Uri uri, String[] projection, String selection,
                        String[] selectionArgs, String sortOrder) {
        File file = resolve(uri);
        String[] columns = projection == null ? COLUMNS : projection;
        MatrixCursor cursor = new MatrixCursor(columns, 1);
        Object[] row = new Object[columns.length];
        for (int index = 0; index < columns.length; index++) {
            if (OpenableColumns.DISPLAY_NAME.equals(columns[index])) {
                row[index] = file.getName();
            } else if (OpenableColumns.SIZE.equals(columns[index])) {
                row[index] = file.length();
            } else {
                row[index] = null;
            }
        }
        cursor.addRow(row);
        return cursor;
    }

    @Override
    public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        if (!"r".equals(mode)) {
            throw new FileNotFoundException("纸单是只读的");
        }
        File file = resolve(uri);
        if (!file.isFile()) {
            throw new FileNotFoundException(file.getAbsolutePath());
        }
        return ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY);
    }

    private static File resolve(Uri uri) {
        List<String> segments = uri.getPathSegments();
        if (segments.size() != 3 || !"paper".equals(segments.get(0))) {
            throw new IllegalArgumentException("纸单路径无效");
        }
        String month = segments.get(1);
        String name = segments.get(2);
        if (!month.matches("\\d{4}-\\d{2}") || name.contains("/") || name.contains("\\")
                || name.startsWith(".") || !name.toLowerCase(java.util.Locale.ROOT).endsWith(".pdf")) {
            throw new IllegalArgumentException("纸单路径无效");
        }
        try {
            File root = PaperStore.root().getCanonicalFile();
            File file = new File(new File(root, month), name).getCanonicalFile();
            if (!file.toPath().startsWith(root.toPath()) || !file.isFile()) {
                throw new IllegalArgumentException("纸单不在目录内");
            }
            return file;
        } catch (IllegalArgumentException error) {
            throw error;
        } catch (Exception error) {
            throw new IllegalArgumentException("纸单路径读不到", error);
        }
    }

    @Override
    public Uri insert(Uri uri, ContentValues values) {
        throw new UnsupportedOperationException("纸单只读");
    }

    @Override
    public int delete(Uri uri, String selection, String[] selectionArgs) {
        throw new UnsupportedOperationException("纸单只读");
    }

    @Override
    public int update(Uri uri, ContentValues values, String selection, String[] selectionArgs) {
        throw new UnsupportedOperationException("纸单只读");
    }
}
