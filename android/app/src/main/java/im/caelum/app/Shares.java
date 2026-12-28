// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.
package im.caelum.app;

import android.content.ContentResolver;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Handler;
import android.os.Looper;
import android.os.Parcelable;
import android.provider.OpenableColumns;
import android.util.Log;
import android.webkit.MimeTypeMap;
import android.widget.Toast;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.util.ArrayList;
import java.util.List;
import java.util.UUID;

/**
 * What the user shares with this app from another one. A text goes to Rust as
 * it is. Files are copied into the cache first, as the other app lends them
 * only for a while.
 */
final class Shares {
    /** How long the copies stay, as other media does (KEPT in media.rs). */
    private static final long KEPT_MS = 14L * 24 * 60 * 60 * 1000;
    /** When to say that the files take a while, as those of a cloud may. */
    private static final long SLOW_MS = 1000;
    /** The longest name of a copy; file systems take 255 bytes. */
    private static final int NAME_LENGTH = 80;

    private Shares() {}

    /** Takes what {@code intent} shares, if it does. Returns whether so. */
    static boolean take(Context context, Intent intent) {
        String action = intent.getAction();
        boolean several = Intent.ACTION_SEND_MULTIPLE.equals(action);
        if (!several && !Intent.ACTION_SEND.equals(action)) return false;
        // Only once, though the activity may see this intent again.
        intent.setAction(Intent.ACTION_MAIN);
        List<Uri> uris = new ArrayList<>();
        String text = "";
        try {
            text = text(intent);
            uris = files(intent, several);
        } catch (RuntimeException e) {
            // Any app may send anything.
            Log.w(BuildConfig.FLAVOR, "cannot read what was shared", e);
        }
        if (uris.isEmpty()) {
            nativeShared(text, new String[0], 0);
        } else {
            Context app = context.getApplicationContext();
            List<Uri> shared = uris;
            String caption = text;
            new Thread(() -> copy(app, caption, shared), "shared-files").start();
        }
        return true;
    }

    private static String text(Intent intent) {
        CharSequence text = intent.getCharSequenceExtra(Intent.EXTRA_TEXT);
        // Browsers send a page's title along with its link: that is enough.
        if (text == null) text = intent.getCharSequenceExtra(Intent.EXTRA_SUBJECT);
        return text == null ? "" : text.toString();
    }

    // The ones that say the type came with Android 13.
    @SuppressWarnings("deprecation")
    private static List<Uri> files(Intent intent, boolean several) {
        List<Uri> uris = new ArrayList<>();
        if (several) {
            List<Parcelable> streams = intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM);
            if (streams != null) {
                for (Parcelable stream : streams) {
                    if (stream instanceof Uri) uris.add((Uri) stream);
                }
            }
        } else {
            Parcelable stream = intent.getParcelableExtra(Intent.EXTRA_STREAM);
            if (stream instanceof Uri) uris.add((Uri) stream);
        }
        return uris;
    }

    private static void copy(Context context, String text, List<Uri> uris) {
        Handler main = new Handler(Looper.getMainLooper());
        Runnable slow = () -> Toast.makeText(
                context, "Getting what you shared…", Toast.LENGTH_LONG).show();
        main.postDelayed(slow, SLOW_MS);
        File folder = new File(context.getCacheDir(), "shared");
        forgetOld(folder);
        List<String> paths = new ArrayList<>();
        for (Uri uri : uris) {
            try {
                paths.add(copy(context.getContentResolver(), uri, folder).getAbsolutePath());
            } catch (IOException | RuntimeException e) {
                Log.w(BuildConfig.FLAVOR, "cannot read a shared file", e);
            }
        }
        main.removeCallbacks(slow);
        nativeShared(text, paths.toArray(new String[0]), uris.size() - paths.size());
    }

    private static File copy(ContentResolver resolver, Uri uri, File folder) throws IOException {
        // A file: address could name one of this app's own.
        if (!ContentResolver.SCHEME_CONTENT.equals(uri.getScheme())) {
            throw new IOException("not lent by another app");
        }
        // Each in a folder of its own, to keep its name.
        File own = new File(folder, UUID.randomUUID().toString());
        if (!own.mkdirs()) throw new IOException("no folder for it");
        File file = new File(own, name(resolver, uri));
        try (InputStream input = resolver.openInputStream(uri);
             FileOutputStream output = new FileOutputStream(file)) {
            if (input == null) throw new IOException("nothing to read");
            byte[] buffer = new byte[64 * 1024];
            int count;
            while ((count = input.read(buffer)) != -1) output.write(buffer, 0, count);
        } catch (IOException | RuntimeException e) {
            forget(own);
            throw e;
        }
        return file;
    }

    /** What to call the copy, whatever the other app calls the file. */
    private static String name(ContentResolver resolver, Uri uri) {
        String name = null;
        try (Cursor cursor = resolver.query(
                uri, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (cursor != null && cursor.moveToFirst()) name = cursor.getString(0);
        } catch (RuntimeException e) {
            Log.w(BuildConfig.FLAVOR, "a shared file has no name", e);
        }
        if (name == null || name.isEmpty()) name = uri.getLastPathSegment();
        if (name == null) name = "";
        name = name.replaceAll("[/\\\\\\p{Cntrl}]", "_");
        if (name.isEmpty() || name.equals(".") || name.equals("..")) name = "file";
        // Whether it is a picture goes by how its name ends.
        if (name.lastIndexOf('.') <= 0) {
            String ending = MimeTypeMap.getSingleton()
                    .getExtensionFromMimeType(resolver.getType(uri));
            if (ending != null) name += "." + ending;
        }
        int length = name.length();
        return length <= NAME_LENGTH ? name : name.substring(length - NAME_LENGTH);
    }

    private static void forgetOld(File folder) {
        File[] copies = folder.listFiles();
        if (copies == null) return;
        long before = System.currentTimeMillis() - KEPT_MS;
        for (File copy : copies) {
            if (copy.lastModified() < before) forget(copy);
        }
    }

    /** Deletes the folder of a copy. */
    private static void forget(File own) {
        File[] files = own.listFiles();
        if (files != null) {
            for (File file : files) file.delete();
        }
        own.delete();
    }

    /** What the user shared, and how many of its files could not be read. */
    private static native void nativeShared(String text, String[] files, int unread);
}
