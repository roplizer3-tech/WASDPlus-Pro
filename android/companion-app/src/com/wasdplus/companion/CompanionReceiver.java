package com.wasdplus.companion;

import android.app.ActivityManager;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.drawable.Drawable;
import android.media.AudioManager;
import android.net.wifi.WifiInfo;
import android.net.wifi.WifiManager;
import android.os.BatteryManager;
import android.util.Base64;
import android.util.Log;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.nio.charset.StandardCharsets;
import java.util.List;

public final class CompanionReceiver extends BroadcastReceiver {
    private static final String TAG = "WASDCompanion";

    @Override
    public void onReceive(Context context, Intent intent) {
        final String cmd = intent != null ? intent.getStringExtra("cmd") : null;
        if (cmd == null) return;

        if ("mic_test".equals(cmd)) {
            Intent act = new Intent(context, MainActivity.class);
            act.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
            act.putExtra("cmd", "mic_test_fg");
            act.putExtra("auto_finish", true);
            context.startActivity(act);
            return;
        }

        final PendingResult pending = goAsync();
        final Intent intentCopy = intent;
        new Thread(() -> {
            try {
                if ("list_apps".equals(cmd)) {
                    handleListApps(context);
                } else if ("device_status".equals(cmd)) {
                    handleDeviceStatus(context);
                } else if ("set_volume".equals(cmd)) {
                    handleSetVolume(context, intentCopy);
                }
            } catch (Throwable t) {
                Log.e(TAG, "Command failed: " + cmd, t);
            } finally {
                pending.finish();
            }
        }, "wasd-companion-worker").start();
    }

    private static void handleListApps(Context ctx) throws Exception {
        PackageManager pm = ctx.getPackageManager();
        Intent launchIntent = new Intent(Intent.ACTION_MAIN);
        launchIntent.addCategory(Intent.CATEGORY_LAUNCHER);

        List<android.content.pm.ResolveInfo> resolved = pm.queryIntentActivities(launchIntent, 0);
        StringBuilder sb = new StringBuilder();
        sb.append("[\n");
        int count = 0;

        for (android.content.pm.ResolveInfo ri : resolved) {
            if (ri.activityInfo == null) continue;
            ApplicationInfo ai = ri.activityInfo.applicationInfo;
            String pkg = ai.packageName;
            String label = ri.loadLabel(pm).toString();
            boolean isSystem = (ai.flags & ApplicationInfo.FLAG_SYSTEM) != 0;

            String iconB64 = "";
            try {
                Drawable icon = ri.loadIcon(pm);
                Bitmap bmp = Bitmap.createBitmap(48, 48, Bitmap.Config.ARGB_8888);
                Canvas canvas = new Canvas(bmp);
                icon.setBounds(0, 0, 48, 48);
                icon.draw(canvas);
                ByteArrayOutputStream baos = new ByteArrayOutputStream();
                bmp.compress(Bitmap.CompressFormat.PNG, 85, baos);
                bmp.recycle();
                iconB64 = Base64.encodeToString(baos.toByteArray(), Base64.NO_WRAP);
            } catch (Throwable ignored) {
            }

            if (count > 0) sb.append(",\n");
            sb.append("  {")
                .append("\"packageName\":\"").append(escapeJson(pkg)).append("\",")
                .append("\"label\":\"").append(escapeJson(label)).append("\",")
                .append("\"system\":").append(isSystem).append(',')
                .append("\"iconBase64\":\"").append(iconB64).append("\"")
                .append('}');
            count++;
        }
        sb.append("\n]");

        writeExternalFile(ctx, "apps.json", sb.toString());
        Log.i(TAG, "WASD_COMPANION_APPS_DONE count=" + count);
    }

    private static void handleDeviceStatus(Context ctx) throws Exception {
        float tempC = 0.0f;
        Intent bat = ctx.registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
        if (bat != null) {
            tempC = bat.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, 0) / 10.0f;
        }

        long ramTotalMb = 0;
        long ramAvailMb = 0;
        ActivityManager am = (ActivityManager) ctx.getSystemService(Context.ACTIVITY_SERVICE);
        if (am != null) {
            ActivityManager.MemoryInfo mi = new ActivityManager.MemoryInfo();
            am.getMemoryInfo(mi);
            ramTotalMb = mi.totalMem / (1024L * 1024L);
            ramAvailMb = mi.availMem / (1024L * 1024L);
        }

        int wifiRssi = -127;
        try {
            WifiManager wm = (WifiManager) ctx.getApplicationContext().getSystemService(Context.WIFI_SERVICE);
            if (wm != null) {
                WifiInfo wi = wm.getConnectionInfo();
                if (wi != null) wifiRssi = wi.getRssi();
            }
        } catch (Throwable ignored) {
        }

        int mediaVol = 0, mediaMax = 15, voiceVol = 0, voiceMax = 5;
        AudioManager aud = (AudioManager) ctx.getSystemService(Context.AUDIO_SERVICE);
        if (aud != null) {
            mediaVol = aud.getStreamVolume(AudioManager.STREAM_MUSIC);
            mediaMax = aud.getStreamMaxVolume(AudioManager.STREAM_MUSIC);
            voiceVol = aud.getStreamVolume(AudioManager.STREAM_VOICE_CALL);
            voiceMax = aud.getStreamMaxVolume(AudioManager.STREAM_VOICE_CALL);
        }

        String json = "{"
            + "\"batteryTempC\":" + tempC + ","
            + "\"ramUsedMb\":" + Math.max(0, ramTotalMb - ramAvailMb) + ","
            + "\"ramTotalMb\":" + ramTotalMb + ","
            + "\"wifiRssi\":" + wifiRssi + ","
            + "\"mediaVol\":" + mediaVol + ","
            + "\"mediaMaxVol\":" + mediaMax + ","
            + "\"voiceVol\":" + voiceVol + ","
            + "\"voiceMaxVol\":" + voiceMax
            + "}";
        writeExternalFile(ctx, "status.json", json);
    }

    private static void handleSetVolume(Context ctx, Intent intent) {
        AudioManager aud = (AudioManager) ctx.getSystemService(Context.AUDIO_SERVICE);
        if (aud == null || intent == null) return;
        int mediaPct = intent.getIntExtra("media_pct", -1);
        if (mediaPct >= 0) {
            int max = aud.getStreamMaxVolume(AudioManager.STREAM_MUSIC);
            int target = Math.round((Math.min(100, mediaPct) / 100.0f) * max);
            aud.setStreamVolume(AudioManager.STREAM_MUSIC, target, 0);
        }
        int voicePct = intent.getIntExtra("voice_pct", -1);
        if (voicePct >= 0) {
            int max = aud.getStreamMaxVolume(AudioManager.STREAM_VOICE_CALL);
            int target = Math.round((Math.min(100, voicePct) / 100.0f) * max);
            aud.setStreamVolume(AudioManager.STREAM_VOICE_CALL, target, 0);
        }
    }

    private static void writeExternalFile(Context ctx, String name, String content) throws Exception {
        File dir = ctx.getExternalFilesDir(null);
        if (dir != null) {
            dir.mkdirs();
            File out = new File(dir, name);
            try (FileOutputStream fos = new FileOutputStream(out)) {
                fos.write(content.getBytes(StandardCharsets.UTF_8));
            }
        }
    }

    static String escapeJson(String s) {
        if (s == null) return "";
        StringBuilder out = new StringBuilder(s.length());
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c == '"') out.append("\\\"");
            else if (c == '\\') out.append("\\\\");
            else if (c == '\n') out.append("\\n");
            else if (c == '\r') out.append("\\r");
            else if (c < 0x20) out.append(' ');
            else out.append(c);
        }
        return out.toString();
    }
}
