// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.
package im.caelum.app;

import android.Manifest;
import android.app.ActivityManager;
import android.content.ActivityNotFoundException;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.provider.Settings;
import android.util.Log;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowManager;
import android.window.OnBackInvokedCallback;
import android.window.OnBackInvokedDispatcher;

import java.lang.ref.WeakReference;

import dev.gpui.mobile.GpuiInputActivity;

/**
 * The Caelum activity: gpui-mobile's input activity plus soft-keyboard
 * height reporting and opening web pages. Reports the bottom safe area
 * and the keyboard height above it separately, in density-independent pixels.
 * Notifications open it with their tag, and links with their address,
 * which go to Rust, as does what the user shares from other apps (Shares).
 */
public class MainActivity extends GpuiInputActivity {
    private static WeakReference<MainActivity> current = new WeakReference<>(null);
    private static volatile Context appContext;

    private boolean canGoBack;
    private OnBackInvokedCallback backCallback;

    /** Only intercept Back while GPUI has a screen or dialog to leave. */
    public void setCanGoBack(boolean enabled) {
        runOnUiThread(() -> {
            if (isDestroyed() || canGoBack == enabled) return;
            canGoBack = enabled;
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                if (enabled) {
                    backCallback = MainActivity::nativeBack;
                    getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                            OnBackInvokedDispatcher.PRIORITY_DEFAULT, backCallback);
                } else {
                    getOnBackInvokedDispatcher().unregisterOnBackInvokedCallback(backCallback);
                    backCallback = null;
                }
            }
        });
    }

    // Older Android versions deliver unconsumed Back keys to the activity.
    @SuppressWarnings("deprecation")
    @Override public void onBackPressed() {
        if (canGoBack) nativeBack();
        else super.onBackPressed();
    }

    private static native void nativeBack();

    /** Opens a web page in the browser. Called from Rust on any thread. */
    public static void openUrl(String url) {
        MainActivity activity = current.get();
        if (activity == null) {
            Log.w(BuildConfig.FLAVOR, "no activity to open a page from");
            return;
        }
        activity.runOnUiThread(() -> {
            try {
                activity.startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url)));
            } catch (ActivityNotFoundException e) {
                Log.w(BuildConfig.FLAVOR, "no app opens web pages", e);
            }
        });
    }

    /**
     * Keeps the app's window out of screenshots and recordings, and out of the
     * list of recent apps, or no longer. Before Android 13 the second comes
     * only with the first. Called from Rust on any thread.
     */
    public static void protect(boolean screenshots, boolean recents) {
        MainActivity activity = current.get();
        if (activity == null) return;
        activity.runOnUiThread(() -> {
            if (screenshots) {
                activity.getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
            } else {
                activity.getWindow().clearFlags(WindowManager.LayoutParams.FLAG_SECURE);
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                activity.setRecentsScreenshotEnabled(!recents);
            }
        });
    }

    /**
     * Has Android erase everything it keeps for the app, as "Clear storage" in
     * its settings does, which ends the process. Called from Rust on any thread.
     */
    public static void eraseEverything() {
        ActivityManager manager = appContext.getSystemService(ActivityManager.class);
        if (manager == null || !manager.clearApplicationUserData()) {
            throw new IllegalStateException("Android did not erase the app's data");
        }
    }

    /** Opens what the system lets the user choose for this app. */
    void openAppSettings() {
        try {
            startActivity(new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                    Uri.fromParts("package", getPackageName(), null)));
        } catch (ActivityNotFoundException e) {
            Log.w(BuildConfig.FLAVOR, "no settings for the app", e);
        }
    }

    /** The application's context, for notifications and the service. */
    static Context appContext() {
        return appContext;
    }

    /** Sets the context where the process runs without the activity. */
    static void useContext(Context context) {
        if (appContext == null) appContext = context.getApplicationContext();
    }

    /** The activity, while it exists; the app then runs and is connected. */
    static MainActivity current() {
        MainActivity activity = current.get();
        return activity == null || activity.isDestroyed() ? null : activity;
    }

    /**
     * Asks for permission to post notifications, which Android 13 and later
     * want at run time. Android stops asking once the user declined twice.
     */
    static void requestNotificationPermission() {
        MainActivity activity = current.get();
        if (activity == null || Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return;
        activity.runOnUiThread(() -> {
            if (activity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
                    != PackageManager.PERMISSION_GRANTED) {
                activity.requestPermissions(
                        new String[] {Manifest.permission.POST_NOTIFICATIONS}, 1);
            }
        });
    }

    @Override protected void onCreate(Bundle state) {
        // Rust may notify as soon as the library runs in super.onCreate.
        appContext = getApplicationContext();
        super.onCreate(state);
        // super.onCreate loaded the library.
        Push.nativeLoaded = true;
        current = new WeakReference<>(this);
        opened(getIntent());
        View decor = getWindow().getDecorView();
        decor.setOnApplyWindowInsetsListener((view, insets) -> {
            reportBottomInsets(insets);
            return view.onApplyWindowInsets(insets);
        });
    }

    @Override public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        // The IME can disappear while another window has focus.
        if (hasFocus) getWindow().getDecorView().requestApplyInsets();
    }

    private void reportBottomInsets(WindowInsets insets) {
        int safe;
        int ime;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            safe = insets.getInsets(WindowInsets.Type.systemBars()
                    | WindowInsets.Type.displayCutout()).bottom;
            ime = insets.getInsets(WindowInsets.Type.ime()).bottom;
        } else {
            // Older Android combines the bars and IME in the system window inset.
            ime = insets.getSystemWindowInsetBottom();
            safe = Math.min(ime, insets.getStableInsetBottom());
        }
        float density = getResources().getDisplayMetrics().density;
        nativeBottomInsets(safe / density, Math.max(0, ime - safe) / density);
    }

    @Override public void onRequestPermissionsResult(
            int request, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(request, permissions, results);
        if (request == Whereabouts.PERMISSION_REQUEST) Whereabouts.answered(this);
        if (request == Whereabouts.CLOSED_REQUEST) Whereabouts.closedAnswered(this);
        if (request == Calls.PERMISSION_REQUEST) Calls.answered();
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request == CallScreen.REQUEST) CallScreen.answered(result, data);
    }

    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        opened(intent);
    }

    private void opened(Intent intent) {
        notificationOpened(intent);
        // A recreated activity, or one opened from the recent apps, gets the
        // intent it had again.
        if (intent == null
                || (intent.getFlags() & Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0
                || Shares.take(this, intent)
                || !Intent.ACTION_VIEW.equals(intent.getAction())) {
            return;
        }
        String link = intent.getDataString();
        intent.setData(null);
        if (link != null) nativeLinkOpened(link);
    }

    private void notificationOpened(Intent intent) {
        String tag = intent == null ? null : intent.getStringExtra(Notifications.EXTRA_TAG);
        if (tag != null) {
            // Only once, though the activity may see this intent again.
            intent.removeExtra(Notifications.EXTRA_TAG);
            String answer = intent.getStringExtra(Notifications.EXTRA_ANSWER);
            if (Notifications.ANSWER_TAKE_LOCKED.equals(answer)) {
                IncomingCallActivity.appStarted(this, tag);
                return;
            }
            boolean takes = Notifications.ANSWER_TAKE.equals(answer);
            nativeNotificationOpened(tag, takes);
        }
    }

    private static native void nativeBottomInsets(float safe, float keyboard);

    /** Opened from a notification, taking the call it is about if so. */
    private static native void nativeNotificationOpened(String tag, boolean takes);

    /** Opened with a link to somebody or something in a chat. */
    private static native void nativeLinkOpened(String link);
}
