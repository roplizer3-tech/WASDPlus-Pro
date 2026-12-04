package com.wasdplus.companion;

import android.Manifest;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.drawable.Drawable;
import android.media.AudioDeviceInfo;
import android.media.AudioFormat;
import android.media.AudioRecord;
import android.media.MediaRecorder;
import android.os.Process;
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

        final PendingResult pending = goAsync();
        new Thread(() -> {
            try {
                if ("list_apps".equals(cmd)) {
                    handleListApps(context);
                } else if ("mic_test".equals(cmd)) {
                    handleMicTest(context);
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

        File dir = ctx.getExternalFilesDir(null);
        if (dir != null) {
            dir.mkdirs();
            File out = new File(dir, "apps.json");
            try (FileOutputStream fos = new FileOutputStream(out)) {
                fos.write(sb.toString().getBytes(StandardCharsets.UTF_8));
            }
        }
        Log.i(TAG, "WASD_COMPANION_APPS_DONE count=" + count);
    }

    private static void handleMicTest(Context ctx) throws Exception {
        int uid = Process.myUid();
        boolean permGranted = ctx.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED;

        int rate = 16000;
        int minBuf = AudioRecord.getMinBufferSize(rate, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT);
        int bufSize = Math.max(minBuf * 4, 8192);

        int rms = 0;
        int peak = 0;
        int totalSamples = 0;
        int devType = -1;
        String devName = "none";
        String error = "";

        if (!permGranted) {
            error = "RECORD_AUDIO permission not granted";
        } else {
            AudioRecord rec = null;
            try {
                rec = new AudioRecord(
                    MediaRecorder.AudioSource.VOICE_COMMUNICATION,
                    rate,
                    AudioFormat.CHANNEL_IN_MONO,
                    AudioFormat.ENCODING_PCM_16BIT,
                    bufSize);

                if (rec.getState() != AudioRecord.STATE_INITIALIZED) {
                    error = "AudioRecord failed to initialize";
                } else {
                    rec.startRecording();
                    short[] chunk = new short[1600];
                    long maxRms = 0;
                    for (int i = 0; i < 8; i++) {
                        int n = rec.read(chunk, 0, chunk.length);
                        if (n > 0) {
                            totalSamples += n;
                            double sumSq = 0;
                            for (int j = 0; j < n; j++) {
                                int a = Math.abs((int) chunk[j]);
                                if (a > peak) peak = a;
                                sumSq += (double) chunk[j] * chunk[j];
                            }
                            long curRms = Math.round(Math.sqrt(sumSq / n));
                            if (curRms > maxRms) maxRms = curRms;
                        }
                    }
                    rms = (int) maxRms;
                    AudioDeviceInfo dev = rec.getRoutedDevice();
                    if (dev != null) {
                        devType = dev.getType();
                        devName = String.valueOf(dev.getProductName());
                    }
                    rec.stop();
                }
            } catch (Throwable t) {
                error = t.getMessage() != null ? t.getMessage() : t.getClass().getSimpleName();
            } finally {
                if (rec != null) {
                    try { rec.release(); } catch (Throwable ignored) {}
                }
            }
        }

        String json = "{"
            + "\"uid\":" + uid + ","
            + "\"permissionGranted\":" + permGranted + ","
            + "\"rms\":" + rms + ","
            + "\"peak\":" + peak + ","
            + "\"samples\":" + totalSamples + ","
            + "\"devType\":" + devType + ","
            + "\"devName\":\"" + escapeJson(devName) + "\","
            + "\"error\":\"" + escapeJson(error) + "\""
            + "}";

        File dir = ctx.getExternalFilesDir(null);
        if (dir != null) {
            dir.mkdirs();
            File out = new File(dir, "mic_test.json");
            try (FileOutputStream fos = new FileOutputStream(out)) {
                fos.write(json.getBytes(StandardCharsets.UTF_8));
            }
        }
        Log.i(TAG, "WASD_COMPANION_MIC_TEST uid=" + uid + " rms=" + rms + " peak=" + peak + " devType=" + devType + " devName=" + devName + " err=" + error);
    }

    private static String escapeJson(String s) {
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
