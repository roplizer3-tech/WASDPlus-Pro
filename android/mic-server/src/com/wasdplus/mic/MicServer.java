package com.wasdplus.mic;

import android.content.AttributionSource;
import android.content.Context;
import android.content.ContextWrapper;
import android.media.AudioAttributes;
import android.media.AudioDeviceInfo;
import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioRecord;
import android.media.AudioRecordingConfiguration;
import android.media.AudioTrack;
import android.media.MediaRecorder;
import android.net.LocalServerSocket;
import android.net.LocalSocket;
import android.os.Build;
import android.os.Looper;
import android.os.Process;

import java.io.InputStream;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.List;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLong;

public final class MicServer {

    private static final int DEFAULT_SAMPLE_RATE = 48000;
    private static final int CHANNEL_OUT_MONO = AudioFormat.CHANNEL_OUT_MONO; // 4
    private static final int ENCODING_PCM_16BIT = AudioFormat.ENCODING_PCM_16BIT;
    private static final int ROUTE_FLAG_LOOP_BACK = 0x2;

    private static final class ShellContext extends ContextWrapper {
        ShellContext(Context base) {
            super(base);
        }

        @Override
        public String getPackageName() {
            return "com.android.shell";
        }

        @Override
        public String getOpPackageName() {
            return "com.android.shell";
        }

        @Override
        public AttributionSource getAttributionSource() {
            AttributionSource.Builder b = new AttributionSource.Builder(Process.SHELL_UID);
            b.setPackageName("com.android.shell");
            return b.build();
        }

        @Override
        public Context getApplicationContext() {
            return this;
        }
    }

    public static void main(String[] args) {
        if (args.length < 1) {
            System.err.println("Usage: MicServer <socket_name|--selftest> [sampleRate]");
            System.exit(1);
        }

        boolean selfTest = "--selftest".equals(args[0]);
        String socketName = args[0];
        int sampleRate = DEFAULT_SAMPLE_RATE;
        if (args.length >= 2) {
            try {
                int parsed = Integer.parseInt(args[1]);
                if (parsed == 16000 || parsed == 48000 || parsed == 44100) {
                    sampleRate = parsed;
                }
            } catch (NumberFormatException ignored) {
            }
        }

        try {
            Looper.prepareMainLooper();
        } catch (Throwable ignored) {
        }

        Context sysCtx = getSystemContext();
        if (sysCtx == null) {
            System.err.println("WASD_MIC_ERROR: Failed to obtain system context");
            System.exit(2);
        }
        Context context = new ShellContext(sysCtx);

        AudioManager audioManager = (AudioManager) context.getSystemService(Context.AUDIO_SERVICE);
        if (audioManager == null) {
            System.err.println("WASD_MIC_ERROR: AudioManager is null");
            System.exit(3);
        }

        Object audioPolicy = null;
        AudioTrack injectTrack = null;

        try {
            Class<?> mixingRuleClass = Class.forName("android.media.audiopolicy.AudioMixingRule");
            Class<?> mixingRuleBuilderClass = Class.forName("android.media.audiopolicy.AudioMixingRule$Builder");
            Class<?> audioMixClass = Class.forName("android.media.audiopolicy.AudioMix");
            Class<?> audioMixBuilderClass = Class.forName("android.media.audiopolicy.AudioMix$Builder");
            Class<?> audioPolicyClass = Class.forName("android.media.audiopolicy.AudioPolicy");
            Class<?> audioPolicyBuilderClass = Class.forName("android.media.audiopolicy.AudioPolicy$Builder");

            int matchCapturePreset = getStaticInt(mixingRuleClass, "RULE_MATCH_ATTRIBUTE_CAPTURE_PRESET", 2);
            int mixRoleInjector = getStaticInt(mixingRuleClass, "MIX_ROLE_INJECTOR", 2);
            Object ruleBuilder = mixingRuleBuilderClass.getConstructor().newInstance();

            if (Build.VERSION.SDK_INT >= 33) {
                try {
                    mixingRuleBuilderClass.getMethod("setTargetMixRole", int.class).invoke(ruleBuilder, mixRoleInjector);
                } catch (Throwable t) {
                    System.err.println("WASD_MIC_WARN setTargetMixRole: " + t.getMessage());
                }
            }

            Method addMixRuleMethod = null;
            try {
                addMixRuleMethod = mixingRuleBuilderClass.getMethod("addMixRule", int.class, Object.class);
            } catch (NoSuchMethodException ignored) {
            }
            Method addRuleMethod = mixingRuleBuilderClass.getMethod("addRule", AudioAttributes.class, int.class);
            Method setCapturePresetMethod = findCapturePresetMethod();

            int[] presets = new int[]{
                MediaRecorder.AudioSource.DEFAULT,
                MediaRecorder.AudioSource.MIC,
                MediaRecorder.AudioSource.CAMCORDER,
                MediaRecorder.AudioSource.VOICE_RECOGNITION,
                MediaRecorder.AudioSource.VOICE_COMMUNICATION,
                9, // MediaRecorder.AudioSource.UNPROCESSED
                10 // MediaRecorder.AudioSource.VOICE_PERFORMANCE
            };

            for (int preset : presets) {
                AudioAttributes.Builder attrBuilder = new AudioAttributes.Builder();
                setCapturePresetMethod.invoke(attrBuilder, preset);
                AudioAttributes attrs = attrBuilder.build();
                if (addMixRuleMethod != null) {
                    addMixRuleMethod.invoke(ruleBuilder, matchCapturePreset, attrs);
                } else {
                    addRuleMethod.invoke(ruleBuilder, attrs, matchCapturePreset);
                }
            }

            Object mixingRule = mixingRuleBuilderClass.getMethod("build").invoke(ruleBuilder);

            AudioFormat format = new AudioFormat.Builder()
                .setEncoding(ENCODING_PCM_16BIT)
                .setSampleRate(sampleRate)
                .setChannelMask(CHANNEL_OUT_MONO)
                .build();

            Constructor<?> mixCtor = audioMixBuilderClass.getConstructor(mixingRuleClass);
            Object mixBuilder = mixCtor.newInstance(mixingRule);
            audioMixBuilderClass.getMethod("setFormat", AudioFormat.class).invoke(mixBuilder, format);
            audioMixBuilderClass.getMethod("setRouteFlags", int.class).invoke(mixBuilder, ROUTE_FLAG_LOOP_BACK);
            Object audioMix = audioMixBuilderClass.getMethod("build").invoke(mixBuilder);

            Constructor<?> policyCtor = audioPolicyBuilderClass.getConstructor(Context.class);
            Object policyBuilder = policyCtor.newInstance(context);
            try {
                audioPolicyBuilderClass.getMethod("setLooper", Looper.class).invoke(policyBuilder, Looper.getMainLooper());
            } catch (Throwable ignored) {
            }
            audioPolicyBuilderClass.getMethod("addMix", audioMixClass).invoke(policyBuilder, audioMix);
            audioPolicy = audioPolicyBuilderClass.getMethod("build").invoke(policyBuilder);

            int status;
            try {
                Method regStatic = AudioManager.class.getDeclaredMethod("registerAudioPolicyStatic", audioPolicyClass);
                regStatic.setAccessible(true);
                status = (Integer) regStatic.invoke(null, audioPolicy);
            } catch (NoSuchMethodException e) {
                Method reg = AudioManager.class.getMethod("registerAudioPolicy", audioPolicyClass);
                status = (Integer) reg.invoke(audioManager, audioPolicy);
            }
            if (status != 0) {
                System.err.println("WASD_MIC_ERROR: registerAudioPolicy returned " + status);
                System.exit(4);
            }

            Method createSourceMethod = audioPolicyClass.getMethod("createAudioTrackSource", audioMixClass);
            injectTrack = (AudioTrack) createSourceMethod.invoke(audioPolicy, audioMix);
            if (injectTrack == null) {
                System.err.println("WASD_MIC_ERROR: createAudioTrackSource returned null");
                System.exit(5);
            }

            injectTrack.play();

            if (selfTest) {
                runSelfTest(context, injectTrack, sampleRate);
                cleanup(audioManager, audioPolicy, injectTrack);
                System.exit(0);
                return;
            }

            final Object policyRef = audioPolicy;
            final AudioTrack trackRef = injectTrack;
            Runtime.getRuntime().addShutdownHook(new Thread(() -> cleanup(audioManager, policyRef, trackRef)));

            final int frameBytes = (sampleRate / 50) * 2; // 20ms mono 16-bit PCM
            final AtomicLong lastWriteMs = new AtomicLong(System.currentTimeMillis());
            final AtomicBoolean clientConnected = new AtomicBoolean(false);
            final AtomicLong totalRxBytes = new AtomicLong(0);
            final AtomicInteger latestRxRms = new AtomicInteger(0);
            final AtomicInteger latestRxPeak = new AtomicInteger(0);
            final Object writeLock = new Object();

            Thread keepAlive = new Thread(() -> {
                byte[] silence = new byte[frameBytes];
                while (!Thread.currentThread().isInterrupted()) {
                    try {
                        Thread.sleep(20);
                        long idleMs = System.currentTimeMillis() - lastWriteMs.get();
                        if (!clientConnected.get() && idleMs > 250 || idleMs > 600) {
                            synchronized (writeLock) {
                                trackRef.write(silence, 0, silence.length, AudioTrack.WRITE_BLOCKING);
                            }
                            lastWriteMs.set(System.currentTimeMillis());
                            latestRxRms.set(0);
                            latestRxPeak.set(0);
                        }
                    } catch (InterruptedException e) {
                        break;
                    } catch (Throwable ignored) {
                    }
                }
            }, "wasd-mic-keepalive");
            keepAlive.setDaemon(true);
            keepAlive.start();

            Thread telemetry = new Thread(() -> {
                while (!Thread.currentThread().isInterrupted()) {
                    try {
                        Thread.sleep(500);
                        int activeRec = 0;
                        int submixActive = 0;
                        StringBuilder sources = new StringBuilder();
                        try {
                            List<AudioRecordingConfiguration> configs = audioManager.getActiveRecordingConfigurations();
                            if (configs != null) {
                                activeRec = configs.size();
                                for (AudioRecordingConfiguration cfg : configs) {
                                    AudioDeviceInfo dev = cfg.getAudioDevice();
                                    int devType = dev != null ? dev.getType() : -1;
                                    if (devType == AudioDeviceInfo.TYPE_REMOTE_SUBMIX) {
                                        submixActive = 1;
                                    }
                                    boolean sil = false;
                                    try {
                                        sil = cfg.isClientSilenced();
                                    } catch (Throwable ignored2) {
                                    }
                                    int src = cfg.getClientAudioSource();
                                    if (sources.length() > 0) sources.append(',');
                                    sources.append(src).append('@').append(devType).append(sil ? "(silenced)" : "(ok)");
                                }
                            }
                        } catch (Throwable ignored) {
                        }
                        if (sources.length() == 0) sources.append("none");
                        System.out.println(
                            "WASD_MIC_STATS connected=" + (clientConnected.get() ? 1 : 0)
                            + " rxBytes=" + totalRxBytes.get()
                            + " rxRms=" + latestRxRms.get()
                            + " rxPeak=" + latestRxPeak.get()
                            + " activeRec=" + activeRec
                            + " submixActive=" + submixActive
                            + " sources=" + sources
                        );
                        System.out.flush();
                    } catch (InterruptedException e) {
                        break;
                    } catch (Throwable ignored) {
                    }
                }
            }, "wasd-mic-telemetry");
            telemetry.setDaemon(true);
            telemetry.start();

            try (LocalServerSocket serverSocket = new LocalServerSocket(socketName)) {
                System.out.println("WASD_MIC_READY sampleRate=" + sampleRate);
                System.out.flush();

                while (true) {
                    try (LocalSocket client = serverSocket.accept()) {
                        clientConnected.set(true);
                        InputStream in = client.getInputStream();
                        byte[] pcm = new byte[frameBytes];
                        while (true) {
                            int read = readFullyOrEof(in, pcm);
                            if (read <= 0) break;
                            synchronized (writeLock) {
                                injectTrack.write(pcm, 0, read, AudioTrack.WRITE_BLOCKING);
                            }
                            lastWriteMs.set(System.currentTimeMillis());
                            totalRxBytes.addAndGet(read);
                            updatePcmStats(pcm, read, latestRxRms, latestRxPeak);
                        }
                    } catch (Throwable clientErr) {
                        System.err.println("WASD_MIC_CLIENT_WARN: " + clientErr.getMessage());
                    } finally {
                        clientConnected.set(false);
                        latestRxRms.set(0);
                        latestRxPeak.set(0);
                    }
                }
            }
        } catch (Throwable t) {
            t.printStackTrace(System.err);
            System.exit(10);
        } finally {
            cleanup(audioManager, audioPolicy, injectTrack);
        }
    }

    private static void updatePcmStats(byte[] pcm, int bytes, AtomicInteger rmsOut, AtomicInteger peakOut) {
        int samples = bytes / 2;
        if (samples <= 0) return;
        double sumSq = 0;
        int peak = 0;
        for (int i = 0; i < samples; i++) {
            short s = (short) ((pcm[i * 2] & 0xff) | (pcm[i * 2 + 1] << 8));
            int a = Math.abs((int) s);
            if (a > peak) peak = a;
            sumSq += (double) s * s;
        }
        rmsOut.set((int) Math.round(Math.sqrt(sumSq / samples)));
        peakOut.set(peak);
    }

    private static void runSelfTest(Context shellCtx, AudioTrack injectTrack, int sampleRate) throws Exception {
        int recRate = 16000;
        int minBuf = AudioRecord.getMinBufferSize(recRate, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT);
        AudioRecord.Builder rb = new AudioRecord.Builder()
            .setAudioSource(MediaRecorder.AudioSource.VOICE_COMMUNICATION)
            .setAudioFormat(new AudioFormat.Builder()
                .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                .setSampleRate(recRate)
                .setChannelMask(AudioFormat.CHANNEL_IN_MONO)
                .build())
            .setBufferSizeInBytes(Math.max(minBuf * 4, 8192));
        if (Build.VERSION.SDK_INT >= 31) {
            rb.setContext(shellCtx);
        }
        AudioRecord rec = rb.build();
        if (rec.getState() != AudioRecord.STATE_INITIALIZED) {
            System.err.println("SELFTEST_ERROR: AudioRecord not initialized");
            System.exit(6);
        }
        rec.startRecording();

        final int chunkBytes = (sampleRate / 50) * 2;
        final int chunkSamples = chunkBytes / 2;
        final boolean[] running = new boolean[]{true};
        final int[] writeStats = new int[]{0, 0};
        Thread writer = new Thread(() -> {
            byte[] buf = new byte[chunkBytes];
            int sampleIdx = 0;
            while (running[0]) {
                for (int i = 0; i < chunkSamples; i++) {
                    short val = (short) (Math.sin(2.0 * Math.PI * 440.0 * sampleIdx / sampleRate) * 18000);
                    buf[i * 2] = (byte) (val & 0xff);
                    buf[i * 2 + 1] = (byte) ((val >> 8) & 0xff);
                    sampleIdx++;
                }
                int w = injectTrack.write(buf, 0, buf.length, AudioTrack.WRITE_BLOCKING);
                if (w > 0) writeStats[0] += w;
                else writeStats[1] = w;
            }
        });
        writer.start();

        Thread.sleep(350);
        short[] recBuf = new short[1600];
        double maxRms = 0;
        int maxPeak = 0;
        int totalRead = 0;
        int lastRet = -999;
        for (int k = 0; k < 8; k++) {
            int n = rec.read(recBuf, 0, recBuf.length);
            lastRet = n;
            if (n > 0) {
                totalRead += n;
                double sumSq = 0;
                for (int i = 0; i < n; i++) {
                    int a = Math.abs((int) recBuf[i]);
                    if (a > maxPeak) maxPeak = a;
                    sumSq += (double) recBuf[i] * recBuf[i];
                }
                double rms = Math.sqrt(sumSq / n);
                if (rms > maxRms) maxRms = rms;
            }
        }

        running[0] = false;
        writer.join(1000);
        String devType = rec.getRoutedDevice() != null ? String.valueOf(rec.getRoutedDevice().getType()) : "null";
        int recState = rec.getRecordingState();
        rec.stop();
        rec.release();

        System.out.println("SELFTEST_RESULT rms=" + Math.round(maxRms) + " peak=" + maxPeak + " read=" + totalRead + " lastRet=" + lastRet + " recState=" + recState + " written=" + writeStats[0] + " writeErr=" + writeStats[1] + " devType=" + devType + " sampleRate=" + sampleRate);
        System.out.flush();
    }

    private static int readFullyOrEof(InputStream in, byte[] buf) throws Exception {
        int off = 0;
        while (off < buf.length) {
            int n = in.read(buf, off, buf.length - off);
            if (n < 0) {
                return off > 0 ? off : -1;
            }
            off += n;
        }
        return off;
    }

    private static Method findCapturePresetMethod() throws NoSuchMethodException {
        try {
            return AudioAttributes.Builder.class.getMethod("setCapturePreset", int.class);
        } catch (NoSuchMethodException e) {
            return AudioAttributes.Builder.class.getMethod("setInternalCapturePreset", int.class);
        }
    }

    private static int getStaticInt(Class<?> cls, String name, int fallback) {
        try {
            Field f = cls.getField(name);
            return f.getInt(null);
        } catch (Throwable ignored) {
            return fallback;
        }
    }

    private static Context getSystemContext() {
        try {
            Class<?> atClass = Class.forName("android.app.ActivityThread");
            Object at = atClass.getMethod("systemMain").invoke(null);
            return (Context) atClass.getMethod("getSystemContext").invoke(at);
        } catch (Throwable t) {
            t.printStackTrace(System.err);
            return null;
        }
    }

    private static void cleanup(AudioManager am, Object policy, AudioTrack track) {
        try {
            if (track != null) {
                track.stop();
                track.release();
            }
        } catch (Throwable ignored) {
        }
        try {
            if (policy != null && am != null) {
                Class<?> audioPolicyClass = Class.forName("android.media.audiopolicy.AudioPolicy");
                try {
                    AudioManager.class.getMethod("unregisterAudioPolicy", audioPolicyClass).invoke(am, policy);
                } catch (NoSuchMethodException e) {
                    AudioManager.class.getMethod("unregisterAudioPolicyAsync", audioPolicyClass).invoke(am, policy);
                }
            }
        } catch (Throwable ignored) {
        }
    }
}
