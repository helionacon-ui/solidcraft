package com.craft.android;

import android.app.NativeActivity;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Environment;
import android.provider.DocumentsContract;
import android.provider.MediaStore;
import android.provider.OpenableColumns;
import android.webkit.MimeTypeMap;

import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/**
 * The Craft app's NativeActivity, with the one thing NativeActivity can't do from Rust: show
 * Android's own file picker (Recent, Downloads, Drive, …) and hand back what was chosen.
 *
 * Rust calls {@link #pick} (any thread) and polls {@link #take} until the answer is there. Each
 * answer is a list of plain paths the app reads and writes with its own code: the file's real
 * path where it lives in the device's storage (so Save writes it in place), else a copy in the
 * app's cache (a file from Drive or another app). An empty list is a cancel.
 */
public class CraftActivity extends NativeActivity {
    /** What {@link #pick} asks for. */
    public static final int FILE = 0, FILES = 1, FOLDER = 2, SAVE = 3;

    private final Map<Integer, String[]> answers = new HashMap<>();
    private final Map<Integer, Integer> kinds = new HashMap<>();
    private int next = 7000;

    /** Opens the system picker; returns the ticket to {@link #take} its answer with. */
    public int pick(final int kind, final String[] extensions, final String name) {
        final int ticket;
        synchronized (answers) {
            ticket = next++;
            kinds.put(ticket, kind);
        }
        runOnUiThread(() -> {
            try {
                Intent intent;
                if (kind == FOLDER) {
                    intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
                } else if (kind == SAVE) {
                    intent = new Intent(Intent.ACTION_CREATE_DOCUMENT);
                    intent.addCategory(Intent.CATEGORY_OPENABLE);
                    String mime = name == null ? null : mimeOf(extensionOf(name));
                    intent.setType(mime == null ? "application/octet-stream" : mime);
                    if (name != null) intent.putExtra(Intent.EXTRA_TITLE, name);
                } else {
                    intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
                    intent.addCategory(Intent.CATEGORY_OPENABLE);
                    intent.setType("*/*");
                    String[] mimes = mimesOf(extensions);
                    if (mimes != null) intent.putExtra(Intent.EXTRA_MIME_TYPES, mimes);
                    if (kind == FILES) intent.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
                }
                startActivityForResult(intent, ticket);
            } catch (Exception e) {
                answer(ticket, new String[0]);
            }
        });
        return ticket;
    }

    /** The answer to ticket {@code ticket}, once there (then forgotten), else null. */
    public String[] take(int ticket) {
        synchronized (answers) {
            return answers.remove(ticket);
        }
    }

    @Override
    protected void onActivityResult(int ticket, int result, Intent data) {
        super.onActivityResult(ticket, result, data);
        final Integer kind;
        synchronized (answers) {
            kind = kinds.remove(ticket);
        }
        if (kind == null) return;
        if (result != RESULT_OK || data == null) {
            answer(ticket, new String[0]);
            return;
        }
        // Copying a large file from another app takes a moment: not on the UI thread.
        new Thread(() -> answer(ticket, paths(kind, data)), "file-picker").start();
    }

    private void answer(int ticket, String[] paths) {
        synchronized (answers) {
            answers.put(ticket, paths);
        }
    }

    private String[] paths(int kind, Intent data) {
        List<String> out = new ArrayList<>();
        if (kind == FOLDER) {
            Uri tree = data.getData();
            String path = tree == null ? null : storagePath(DocumentsContract.getTreeDocumentId(tree));
            if (path != null) out.add(path);
            return out.toArray(new String[0]);
        }
        List<Uri> uris = new ArrayList<>();
        if (data.getClipData() != null) {
            for (int i = 0; i < data.getClipData().getItemCount(); i++) uris.add(data.getClipData().getItemAt(i).getUri());
        } else if (data.getData() != null) {
            uris.add(data.getData());
        }
        for (Uri uri : uris) {
            String path = realPath(uri);
            if (path != null && (kind == SAVE ? new File(path).getParentFile() != null : new File(path).canRead())) {
                out.add(path);
            } else if (kind != SAVE) {
                String copy = copyToCache(uri);
                if (copy != null) out.add(copy);
            }
        }
        return out.toArray(new String[0]);
    }

    /** {@code primary:Download/a.pdf} → /storage/emulated/0/Download/a.pdf; a card's id → /storage/<id>/… */
    private static String storagePath(String documentId) {
        if (documentId == null) return null;
        int colon = documentId.indexOf(':');
        if (colon < 0) return null;
        String volume = documentId.substring(0, colon), relative = documentId.substring(colon + 1);
        String root = "primary".equalsIgnoreCase(volume) ? Environment.getExternalStorageDirectory().getPath() : "/storage/" + volume;
        return relative.isEmpty() ? root : root + "/" + relative;
    }

    /** The file's path in the device's storage, when the picker's answer names one. */
    private String realPath(Uri uri) {
        try {
            if (!DocumentsContract.isDocumentUri(this, uri)) return null;
            String authority = uri.getAuthority(), id = DocumentsContract.getDocumentId(uri);
            if ("com.android.externalstorage.documents".equals(authority)) return storagePath(id);
            if ("com.android.providers.downloads.documents".equals(authority) && id.startsWith("raw:")) return id.substring(4);
            if ("com.android.providers.media.documents".equals(authority)) {
                String[] parts = id.split(":");
                if (parts.length == 2) {
                    Uri files = MediaStore.Files.getContentUri("external");
                    try (Cursor c = getContentResolver().query(files, new String[] {MediaStore.MediaColumns.DATA}, "_id=?", new String[] {parts[1]}, null)) {
                        if (c != null && c.moveToFirst()) return c.getString(0);
                    }
                }
            }
        } catch (Exception ignored) {
            // A provider that won't say: the file is copied instead.
        }
        return null;
    }

    /** A copy of the file in the app's cache, under its own name. */
    private String copyToCache(Uri uri) {
        String name = "file";
        try (Cursor c = getContentResolver().query(uri, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst() && c.getString(0) != null) name = c.getString(0).replace('/', '_');
        } catch (Exception ignored) {
            // keep "file"
        }
        File dir = new File(getCacheDir(), "picked/" + System.nanoTime());
        if (!dir.mkdirs()) return null;
        File target = new File(dir, name);
        try (InputStream in = getContentResolver().openInputStream(uri); OutputStream out = new FileOutputStream(target)) {
            if (in == null) return null;
            byte[] buffer = new byte[1 << 16];
            for (int n; (n = in.read(buffer)) > 0; ) out.write(buffer, 0, n);
            return target.getPath();
        } catch (Exception e) {
            return null;
        }
    }

    private static String extensionOf(String name) {
        int dot = name.lastIndexOf('.');
        return dot < 0 ? "" : name.substring(dot + 1);
    }

    private static String mimeOf(String extension) {
        return extension.isEmpty() ? null : MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension.toLowerCase());
    }

    /** The types of {@code extensions}, or null (any file) when one of them has no known type. */
    private static String[] mimesOf(String[] extensions) {
        if (extensions == null || extensions.length == 0) return null;
        List<String> mimes = new ArrayList<>();
        for (String extension : extensions) {
            String mime = mimeOf(extension);
            if (mime == null) return null;
            if (!mimes.contains(mime)) mimes.add(mime);
        }
        return mimes.toArray(new String[0]);
    }
}
