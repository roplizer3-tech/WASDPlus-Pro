package com.wasdplus.companion;

import android.Manifest;
import android.app.Activity;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.media.AudioDeviceInfo;
import android.media.AudioFormat;
import android.media.AudioRecord;
import android.media.AudioRecordingConfiguration;
import android.media.MediaRecorder;
import android.os.Build;
import android.os.Bundle;
import android.os.Process;
import android.util.Log;
import android.view.Gravity;
import android.widget.LinearLayout;
import android.widget.TextView;

import java.io.File;
import java.io.FileOutputStream;
import java.nio.charset.StandardCharsets;

public final class MainActivity extends Activity {
    private static final String TAG = "WASDCompanion";
    private TextView statusView;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);

        LinearLayout layout = new LinearLayout(this);
        layout.setOrientation(LinearLayout.VERTICAL);
        layout.setGravity(Gravity.CENTER);
        layout.setBackgroundColor(Color.parseColor("#080B11"));
        layout.setPadding(48, 48, 48, 48);

        TextView title = new TextView(this);
        title.setText("WASD+ Pro Companion v2.0");
        title.setTextColor(Color.parseColor("#00E5FF"));
        title.setTextSize(22f);
        title.setGravity(Gravity.CENTER);
        layout.addView(title);

        statusView = new TextView(this);
        boolean micOk = checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED;
        statusView.setText(micOk
            ? "Connected USB Helper Ready (RECORD_AUDIO granted)"
            : "Waiting for RECORD_AUDIO permission...");
        statusView.setTextColor(Color.parseColor("#CBD5E1"));
        statusView.setTextSize(14f);
        statusView.setGravity(Gravity.CENTER);
        statusView.setPadding(0, 24, 0, 0);
        layout.addView(statusView);

        setContentView(layout);

        if (!micOk) {
            requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO}, 101);
        } else {
            handleLaunchIntent(getIntent());
        }
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        handleLaunchIntent(intent);
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode == 101 && grantResults.length > 0 && grantResults[0] == PackageManager.PERMISSION_GRANTED) {
            if (statusView != null) {
                statusView.setText("RECORD_AUDIO granted — Ready");
            }
            handleLaunchIntent(getIntent());
        }
    }

    private void handleLaunchIntent(Intent intent) {
        if (intent == null) return;
        String cmd = intent.getStringExtra("cmd");
        if (!"mic_test_fg".equals(cmd)) return;

        final boolean autoFinish = intent.getBooleanExtra("auto_finish", false);
        new Thread(() -> {
            String summary = runForegroundMicProbe();
            runOnUiThread(() -> {
                if (statusView != null) {
                    statusView.setText(summary);
                }
                if (autoFinish) {
                    finish();
                }
            });
        }, "wasd-fg-mic-test").start();
    }

    private String runForegroundMicProbe() {
        int uid = Process.myUid();
        boolean permGranted = checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED;

        int rms = 0;
        int peak = 0;
        int totalSamples = 0;
        int devType = -1;
        String devName = "none";
        boolean silenced = false;
        String error = "";

        if (!permGranted) {
            error = "RECORD_AUDIO permission not granted";
        } else {
            int[] rates = new int[]{48000, 16000};
            for (int rate : rates) {
                AudioRecord rec = null;
                try {
                    int minBuf = AudioRecord.getMinBufferSize(rate, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT);
                    int bufSize = Math.max(minBuf * 4, 16384);
                    rec = new AudioRecord(
                        MediaRecorder.AudioSource.VOICE_COMMUNICATION,
                        rate,
                        AudioFormat.CHANNEL_IN_MONO,
                        AudioFormat.ENCODING_PCM_16BIT,
                        bufSize
                    );
                    if (rec.getState() != AudioRecord.STATE_INITIALIZED) {
                        error = "AudioRecord not initialized at " + rate;
                        continue;
                    }
                    rec.startRecording();
                    short[] chunk = new short[rate / 10];
                    long maxRms = 0;
                    for (int i = 0; i < 10; i++) {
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
                    if (Build.VERSION.SDK_INT >= 29) {
                        AudioRecordingConfiguration cfg = rec.getActiveRecordingConfiguration();
                        if (cfg != null) {
                            silenced = cfg.isClientSilenced();
                        }
                    }
                    rec.stop();
                    error = "";
                    break;
                } catch (Throwable t) {
                    error = t.getMessage() != null ? t.getMessage() : t.getClass().getSimpleName();
                } finally {
                    if (rec != null) {
                        try { rec.release(); } catch (Throwable ignored) {}
                    }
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
            + "\"devName\":\"" + CompanionReceiver.escapeJson(devName) + "\","
            + "\"silenced\":" + silenced + ","
            + "\"error\":\"" + CompanionReceiver.escapeJson(error) + "\""
            + "}";

        try {
            File dir = getExternalFilesDir(null);
            if (dir != null) {
                dir.mkdirs();
                File out = new File(dir, "mic_test.json");
                try (FileOutputStream fos = new FileOutputStream(out)) {
                    fos.write(json.getBytes(StandardCharsets.UTF_8));
                }
            }
        } catch (Throwable t) {
            Log.e(TAG, "Failed writing mic_test.json", t);
        }

        Log.i(TAG, "WASD_COMPANION_MIC_TEST_FG uid=" + uid + " rms=" + rms + " peak=" + peak + " devType=" + devType + " silenced=" + silenced + " err=" + error);
        return "FG Mic Probe: UID=" + uid + " | RMS=" + rms + " | Peak=" + peak + " | Dev=" + devType + " (" + devName + ") | silenced=" + silenced;
    }
}
