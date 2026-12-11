package com.craft.android;

import android.app.ActivityManager;
import android.app.ApplicationExitInfo;
import android.app.NativeActivity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.SharedPreferences;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.os.FileObserver;
import android.provider.DocumentsContract;
import android.provider.MediaStore;
import android.provider.OpenableColumns;
import android.text.InputType;
import android.view.View;
import android.view.ViewGroup;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;
import android.webkit.MimeTypeMap;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/**
 * The Craft app's NativeActivity, with what NativeActivity can't do from Rust:
 *
 * <ul>
 *   <li>show Android's own file picker (Recent, Downloads, Drive, …) and hand back what was chosen;
 *   <li>the on-screen keyboard, with the text it commits (ñ, á, emoji: characters no key event
 *       carries) handed to the app, and no full-screen editor when the phone is on its side;
 *   <li>files another app opens with this one ("Open with"), handed over as paths.
 * </ul>
 *
 * Rust polls {@link #poll} once a frame for what happened since: {@code T<text>} typed text,
 * {@code B} a backspace, {@code E} Enter, {@code O<path>} a file to open.
 *
 * Rust calls {@link #pick} (any thread) and polls {@link #take} until the answer is there. Each
 * answer is a list of plain paths the app reads and writes with its own code: the file's real
 * path where the app can use it there, else a working copy in the app's cache that is written
 * back to the chosen document every time the app saves it ({@link #mirror}). So opening and
 * saving need no storage permission at all. An empty list is a cancel.
 */
public class CraftActivity extends NativeActivity {
    /** What {@link #pick} asks for. */
    public static final int FILE = 0, FILES = 1, FOLDER = 2, SAVE = 3;

    private final Map<Integer, String[]> answers = new HashMap<>();
    private final Map<Integer, Integer> kinds = new HashMap<>();
    private int next = 7000;
    private final List<String> events = new ArrayList<>();
    private View keyboardView;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        try {
            keyboardView = new KeyboardView(this);
            addContentView(keyboardView, new ViewGroup.LayoutParams(1, 1));
        } catch (Exception e) {
            keyboardView = null; // The app falls back to NativeActivity's own keyboard call.
        }
        opened(getIntent());
        new Thread(this::tidyCache, "tidy-cache").start();
        new Thread(this::lastExit, "last-exit").start();
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        opened(intent);
    }

    /** What happened since the last call (see the class comment), or null. */
    public String[] poll() {
        synchronized (events) {
            if (events.isEmpty()) return null;
            String[] out = events.toArray(new String[0]);
            events.clear();
            return out;
        }
    }

    private void emit(String event) {
        synchronized (events) {
            events.add(event);
        }
    }

    /**
     * How the app ended last time, when it did not end normally (a crash in Rust or Java, a crash
     * in native code such as a graphics driver, a hang, the system freeing memory): Android
     * records it (Android 11+), so the report, with its stack trace, is written to
     * last-exit.txt in the app's own shared folder and the app is told with "X<path>".
     * Each exit is reported once.
     */
    private void lastExit() {
        if (Build.VERSION.SDK_INT < 30) return;
        try {
            ActivityManager am = (ActivityManager) getSystemService(Context.ACTIVITY_SERVICE);
            List<ApplicationExitInfo> exits = am.getHistoricalProcessExitReasons(getPackageName(), 0, 1);
            if (exits == null || exits.isEmpty()) return;
            ApplicationExitInfo exit = exits.get(0);
            SharedPreferences seen = getSharedPreferences("craft", MODE_PRIVATE);
            if (exit.getTimestamp() <= seen.getLong("lastExitSeen", 0)) return;
            seen.edit().putLong("lastExitSeen", exit.getTimestamp()).apply();
            int reason = exit.getReason();
            boolean normal = reason == ApplicationExitInfo.REASON_USER_REQUESTED
                    || reason == ApplicationExitInfo.REASON_USER_STOPPED
                    || reason == ApplicationExitInfo.REASON_PACKAGE_UPDATED
                    || reason == ApplicationExitInfo.REASON_OTHER
                    || (reason == ApplicationExitInfo.REASON_EXIT_SELF && exit.getStatus() == 0);
            if (normal) return;
            StringBuilder text = new StringBuilder();
            text.append(reasonName(reason)).append(" (status ").append(exit.getStatus()).append(")\n");
            if (exit.getDescription() != null) text.append(exit.getDescription()).append('\n');
            text.append("when: ").append(new java.util.Date(exit.getTimestamp())).append('\n');
            text.append("memory: ").append(exit.getPss() / 1024).append(" MB pss, ")
                    .append(exit.getRss() / 1024).append(" MB rss\n");
            text.append("device: ").append(Build.MANUFACTURER).append(' ').append(Build.MODEL)
                    .append(", Android ").append(Build.VERSION.RELEASE).append('\n');
            if (reason == ApplicationExitInfo.REASON_CRASH_NATIVE || reason == ApplicationExitInfo.REASON_ANR) {
                try (InputStream trace = exit.getTraceInputStream()) {
                    if (trace != null) text.append('\n').append(readSome(trace, 96 * 1024));
                }
            }
            File folder = getExternalFilesDir(null);
            if (folder == null) folder = getFilesDir();
            File file = new File(folder, "last-exit.txt");
            try (OutputStream out = new FileOutputStream(file)) {
                out.write(text.toString().getBytes(StandardCharsets.UTF_8));
            }
            emit("X" + file.getAbsolutePath());
        } catch (Exception e) {
            // No report: the app starts as usual.
        }
    }

    private static String reasonName(int reason) {
        switch (reason) {
            case ApplicationExitInfo.REASON_CRASH: return "crash (Java)";
            case ApplicationExitInfo.REASON_CRASH_NATIVE: return "crash (native)";
            case ApplicationExitInfo.REASON_ANR: return "not responding";
            case ApplicationExitInfo.REASON_LOW_MEMORY: return "closed for low memory";
            case ApplicationExitInfo.REASON_EXCESSIVE_RESOURCE_USAGE: return "too much CPU or memory";
            case ApplicationExitInfo.REASON_INITIALIZATION_FAILURE: return "failed to start";
            case ApplicationExitInfo.REASON_SIGNALED: return "killed by a signal";
            case ApplicationExitInfo.REASON_EXIT_SELF: return "exited with an error";
            default: return "reason " + reason;
        }
    }

    /** At most `limit` bytes of `in`, as text. Native traces can be large. */
    private static String readSome(InputStream in, int limit) throws java.io.IOException {
        java.io.ByteArrayOutputStream out = new java.io.ByteArrayOutputStream();
        byte[] buffer = new byte[8192];
        int n;
        while (out.size() < limit && (n = in.read(buffer)) > 0) out.write(buffer, 0, Math.min(n, limit - out.size()));
        return out.toString("UTF-8");
    }

    /** Puts `text` on Android's clipboard, so it can be pasted in another app. */
    public boolean copyText(final String text) {
        runOnUiThread(() -> {
            ClipboardManager clipboard = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
            if (clipboard != null) clipboard.setPrimaryClip(ClipData.newPlainText("SolidCraft", text));
        });
        return true;
    }

    /** Opens Android's share sheet with `text` (mail, messages, notes…). */
    public boolean shareText(final String subject, final String text) {
        runOnUiThread(() -> {
            try {
                Intent send = new Intent(Intent.ACTION_SEND);
                send.setType("text/plain");
                send.putExtra(Intent.EXTRA_SUBJECT, subject);
                send.putExtra(Intent.EXTRA_TEXT, text);
                startActivity(Intent.createChooser(send, subject));
            } catch (Exception e) {
                // Nothing to share with.
            }
        });
        return true;
    }

    /** Shows or hides the on-screen keyboard. False when this activity can't (no keyboard view). */
    public boolean showKeyboard(final boolean show) {
        if (keyboardView == null) return false;
        runOnUiThread(() -> {
            try {
                InputMethodManager imm = (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
                if (show) {
                    keyboardView.requestFocus();
                    imm.showSoftInput(keyboardView, 0);
                } else {
                    imm.hideSoftInputFromWindow(keyboardView.getWindowToken(), 0);
                }
            } catch (Exception ignored) {
                // No keyboard service: nothing to show.
            }
        });
        return true;
    }

    /**
     * The view the keyboard types into. Its editor type is "none", so keyboards send plain key
     * events where a key has one (they reach the app as before) and commit everything else as
     * text, which is posted for {@link #poll}.
     */
    private final class KeyboardView extends View {
        KeyboardView(Context context) {
            super(context);
            setFocusable(true);
            setFocusableInTouchMode(true);
        }

        @Override
        public boolean onCheckIsTextEditor() {
            return true;
        }

        @Override
        public InputConnection onCreateInputConnection(EditorInfo out) {
            out.inputType = InputType.TYPE_NULL;
            out.imeOptions = EditorInfo.IME_FLAG_NO_FULLSCREEN | EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_ACTION_NONE;
            return new BaseInputConnection(this, false) {
                @Override
                public boolean commitText(CharSequence text, int newCursorPosition) {
                    if (text == null) return true;
                    StringBuilder run = new StringBuilder();
                    for (int i = 0; i < text.length(); i++) {
                        char c = text.charAt(i);
                        if (c == '\n') {
                            if (run.length() > 0) emit("T" + run);
                            run.setLength(0);
                            emit("E");
                        } else {
                            run.append(c);
                        }
                    }
                    if (run.length() > 0) emit("T" + run);
                    return true;
                }

                @Override
                public boolean deleteSurroundingText(int before, int after) {
                    for (int i = 0; i < Math.max(before, 1); i++) emit("B");
                    return true;
                }
            };
        }
    }

    /** A file another app asked this one to open (VIEW, or SEND with one stream). */
    private void opened(final Intent intent) {
        if (intent == null) return;
        // The emulator test (packaging/android/emulator-test.sh) asks the app to open its picker.
        if (intent.getBooleanExtra("craft.test.pick", false)) emit("P");
        String action = intent.getAction();
        Uri found = null;
        if (Intent.ACTION_VIEW.equals(action)) found = intent.getData();
        else if (Intent.ACTION_SEND.equals(action)) found = intent.getParcelableExtra(Intent.EXTRA_STREAM);
        if (found == null) return;
        final Uri uri = found;
        new Thread(() -> {
            String path = realPath(uri);
            if (path == null || !new File(path).canRead()) path = copyToCache(uri);
            if (path != null) emit("O" + path);
        }, "open-with").start();
    }

    /** Copies of picked files older than two months are deleted, so they don't only pile up. */
    private void tidyCache() {
        try {
            File[] old = new File(getFilesDir(), "picked").listFiles();
            if (old == null) return;
            long cutoff = System.currentTimeMillis() - 60L * 24 * 60 * 60 * 1000;
            for (File dir : old) {
                if (dir.lastModified() >= cutoff) continue;
                File[] inside = dir.listFiles();
                if (inside != null) for (File f : inside) f.delete();
                dir.delete();
            }
        } catch (Exception ignored) {
            // Tidying is best effort.
        }
    }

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
            if (path != null && (kind == SAVE ? writable(path) : new File(path).canRead())) {
                out.add(path);
            } else if (kind == SAVE) {
                // Written in the cache, and from there into the document the person created.
                File target = cacheFile(uri);
                if (target != null) {
                    mirror(target, uri);
                    out.add(target.getPath());
                }
            } else {
                String copy = copyToCache(uri);
                if (copy != null) {
                    mirror(new File(copy), uri);
                    out.add(copy);
                }
            }
        }
        return out.toArray(new String[0]);
    }

    /** Whether the app can write the existing file at {@code path} (it is opened to append nothing). */
    private static boolean writable(String path) {
        try (OutputStream probe = new FileOutputStream(path, true)) {
            return true;
        } catch (Exception e) {
            return false;
        }
    }

    private final List<FileObserver> mirrors = new ArrayList<>();

    /** From now on, each time the app finishes writing {@code file}, its bytes go into {@code uri}. */
    private void mirror(final File file, final Uri uri) {
        final File dir = file.getParentFile();
        if (dir == null) return;
        final String name = file.getName();
        // CLOSE_WRITE: written in place. MOVED_TO: written beside and renamed over (atomic saves).
        FileObserver observer = new FileObserver(dir.getPath(), FileObserver.CLOSE_WRITE | FileObserver.MOVED_TO) {
            @Override
            public void onEvent(int event, String path) {
                if (!name.equals(path)) return;
                try (InputStream in = new FileInputStream(file); OutputStream out = getContentResolver().openOutputStream(uri, "wt")) {
                    if (out == null) return;
                    byte[] buffer = new byte[1 << 16];
                    for (int n; (n = in.read(buffer)) > 0; ) out.write(buffer, 0, n);
                } catch (Exception e) {
                    emit("W" + name); // The app is told the document could not be written back.
                }
            }
        };
        observer.startWatching();
        synchronized (mirrors) {
            mirrors.add(observer);
        }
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
            if ("file".equals(uri.getScheme())) return uri.getPath();
            if (!DocumentsContract.isDocumentUri(this, uri)) {
                // A file manager's own address (content://media/…): its path, where it says.
                return "media".equals(uri.getAuthority()) ? dataColumn(uri, null, null) : null;
            }
            String authority = uri.getAuthority(), id = DocumentsContract.getDocumentId(uri);
            if ("com.android.externalstorage.documents".equals(authority)) return storagePath(id);
            if ("com.android.providers.downloads.documents".equals(authority)) {
                if (id.startsWith("raw:")) return id.substring(4);
                // Android 10+: Downloads lists files by their media id ("msf:123").
                if (id.startsWith("msf:")) return dataColumn(MediaStore.Files.getContentUri("external"), "_id=?", new String[] {id.substring(4)});
                return null;
            }
            if ("com.android.providers.media.documents".equals(authority)) {
                String[] parts = id.split(":");
                if (parts.length == 2) return dataColumn(MediaStore.Files.getContentUri("external"), "_id=?", new String[] {parts[1]});
            }
        } catch (Exception ignored) {
            // A provider that won't say: the file is copied instead.
        }
        return null;
    }

    private String dataColumn(Uri uri, String where, String[] args) {
        try (Cursor c = getContentResolver().query(uri, new String[] {MediaStore.MediaColumns.DATA}, where, args, null)) {
            return c != null && c.moveToFirst() ? c.getString(0) : null;
        } catch (Exception e) {
            return null;
        }
    }

    /** A copy of the file in the app's cache, under its own name. */
    private String copyToCache(Uri uri) {
        File target = cacheFile(uri);
        if (target == null) return null;
        try (InputStream in = getContentResolver().openInputStream(uri); OutputStream out = new FileOutputStream(target)) {
            if (in == null) return null;
            byte[] buffer = new byte[1 << 16];
            for (int n; (n = in.read(buffer)) > 0; ) out.write(buffer, 0, n);
            return target.getPath();
        } catch (Exception e) {
            return null;
        }
    }

    /** Where the document's working copy goes: a folder of its own in the cache, its own name. */
    private File cacheFile(Uri uri) {
        String name = "file";
        try (Cursor c = getContentResolver().query(uri, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst() && c.getString(0) != null) name = c.getString(0).replace('/', '_');
        } catch (Exception ignored) {
            // keep "file"
        }
        File dir = new File(getFilesDir(), "picked/" + System.nanoTime());
        return dir.mkdirs() ? new File(dir, name) : null;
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
