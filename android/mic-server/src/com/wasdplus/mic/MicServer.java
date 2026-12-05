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
import java.io.OutputStream;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.ArrayDeque;
import java.util.Arrays;
import java.util.List;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicReference;

public final class MicServer {

    private static final int DEFAULT_SAMPLE_RATE = 48000;
    private static final int CHANNEL_OUT_MONO = AudioFormat.CHANNEL_OUT_MONO;
    private static final int CHANNEL_IN_STEREO = AudioFormat.CHANNEL_IN_STEREO;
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
            System.err.println("Usage: MicServer <socket_name|--selftest|--duplex <mic_sock|none> <play_sock|none>|--duplex-selftest> [sampleRate]");
            System.exit(1);
        }

        boolean selfTest = false;
        boolean duplexSelfTest = false;
        String micSocketName = null;
        String playSocketName = null;
        int rateArgIdx = 1;

        if ("--selftest".equals(args[0])) {
            selfTest = true;
            rateArgIdx = 1;
        } else if ("--duplex-selftest".equals(args[0])) {
            duplexSelfTest = true;
            rateArgIdx = 1;
        } else if ("--duplex".equals(args[0])) {
            if (args.length < 3) {
                System.err.println("Usage: MicServer --duplex <mic_sock|none> <play_sock|none> [sampleRate]");
                System.exit(1);
            }
            micSocketName = "none".equalsIgnoreCase(args[1]) ? null : args[1];
            playSocketName = "none".equalsIgnoreCase(args[2]) ? null : args[2];
            rateArgIdx = 3;
        } else {
            micSocketName = args[0];
            rateArgIdx = 1;
        }

        int sampleRate = DEFAULT_SAMPLE_RATE;
        if (args.length > rateArgIdx) {
            try {
                int parsed = Integer.parseInt(args[rateArgIdx]);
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

        Object micPolicy = null;
        Object playPolicy = null;
        AudioTrack injectTrack = null;
        AudioRecord playRecord = null;
        boolean wantMic = selfTest || duplexSelfTest || (micSocketName != null);
        boolean wantPlay = duplexSelfTest || (playSocketName != null);

        try {
            Class<?> audioPolicyClass = Class.forName("android.media.audiopolicy.AudioPolicy");
            Class<?> audioMixClass = Class.forName("android.media.audiopolicy.AudioMix");

            Object micMix = wantMic ? buildMicInjectorMix(sampleRate) : null;
            Object playMix = null;
            if (wantPlay) {
                try {
                    playMix = buildPlaybackCaptureMix(sampleRate, !duplexSelfTest);
                } catch (Throwable t) {
                    Throwable cause = (t instanceof java.lang.reflect.InvocationTargetException && t.getCause() != null) ? t.getCause() : t;
                    System.err.println("WASD_PLAY_WARN buildPlaybackCaptureMix: " + cause);
                    cause.printStackTrace(System.err);
                    playMix = null;
                }
            }

            if (micMix != null && playMix != null) {
                // Register combined policy first; if OEM rejects dual mix in one policy, try separate policies.
                Object combined = buildPolicy(context, new Object[]{micMix, playMix});
                int st = registerPolicy(audioManager, audioPolicyClass, combined);
                if (st == 0) {
                    micPolicy = combined;
                    injectTrack = (AudioTrack) audioPolicyClass.getMethod("createAudioTrackSource", audioMixClass).invoke(micPolicy, micMix);
                    playRecord = createPlaybackRecord(context, audioPolicyClass, audioMixClass, micPolicy, playMix, 16000);
                } else {
                    System.err.println("WASD_DUPLEX_WARN combined registerAudioPolicy=" + st + ", falling back to split policies");
                    micPolicy = buildPolicy(context, new Object[]{micMix});
                    int stMic = registerPolicy(audioManager, audioPolicyClass, micPolicy);
                    if (stMic != 0) {
                        System.err.println("WASD_MIC_ERROR: registerAudioPolicy returned " + stMic);
                        System.exit(4);
                    }
                    injectTrack = (AudioTrack) audioPolicyClass.getMethod("createAudioTrackSource", audioMixClass).invoke(micPolicy, micMix);

                    Object sepPlayPolicy = buildPolicy(context, new Object[]{playMix});
                    int stPlay = registerPolicy(audioManager, audioPolicyClass, sepPlayPolicy);
                    if (stPlay == 0) {
                        playPolicy = sepPlayPolicy;
                        playRecord = createPlaybackRecord(context, audioPolicyClass, audioMixClass, playPolicy, playMix, 16000);
                    } else {
                        System.err.println("WASD_PLAY_WARN split registerAudioPolicy=" + stPlay);
                    }
                }
            } else if (micMix != null) {
                micPolicy = buildPolicy(context, new Object[]{micMix});
                int stMic = registerPolicy(audioManager, audioPolicyClass, micPolicy);
                if (stMic != 0) {
                    System.err.println("WASD_MIC_ERROR: registerAudioPolicy returned " + stMic);
                    System.exit(4);
                }
                injectTrack = (AudioTrack) audioPolicyClass.getMethod("createAudioTrackSource", audioMixClass).invoke(micPolicy, micMix);
            } else if (playMix != null) {
                playPolicy = buildPolicy(context, new Object[]{playMix});
                int stPlay = registerPolicy(audioManager, audioPolicyClass, playPolicy);
                if (stPlay == 0) {
                    playRecord = createPlaybackRecord(context, audioPolicyClass, audioMixClass, playPolicy, playMix, 16000);
                } else {
                    System.err.println("WASD_PLAY_WARN solo registerAudioPolicy=" + stPlay);
                }
            }

            if (wantMic && injectTrack == null) {
                System.err.println("WASD_MIC_ERROR: createAudioTrackSource returned null");
                System.exit(5);
            }

            if (injectTrack != null) {
                injectTrack.play();
            }

            boolean duplexPlaybackReady = false;
            if (wantPlay && playRecord == null) {
                System.err.println("WASD_PLAY_WARN: playRecord is null after createAudioRecordSink");
            } else if (playRecord != null) {
                System.err.println("WASD_PLAY_INFO: playRecord.getState()=" + playRecord.getState());
                if (playRecord.getState() == AudioRecord.STATE_INITIALIZED) {
                    try {
                        playRecord.startRecording();
                        duplexPlaybackReady = (playRecord.getRecordingState() == AudioRecord.RECORDSTATE_RECORDING);
                        if (duplexPlaybackReady) {
                            AudioDeviceInfo rdev = playRecord.getRoutedDevice();
                            String pType = rdev != null ? String.valueOf(rdev.getType()) : "null";
                            String pAddr = rdev != null ? String.valueOf(rdev.getAddress()) : "null";
                            System.err.println("WASD_PLAY_INFO: routed playDevType=" + pType + " playDevAddr=" + pAddr);
                        } else {
                            System.err.println("WASD_PLAY_WARN: recState after startRecording=" + playRecord.getRecordingState());
                        }
                    } catch (Throwable t) {
                        System.err.println("WASD_PLAY_WARN startRecording: " + t.getMessage());
                    }
                }
                if (!duplexPlaybackReady) {
                    try {
                        playRecord.release();
                    } catch (Throwable ignored) {
                    }
                    playRecord = null;
                }
            }

            if (selfTest) {
                runSelfTest(context, injectTrack, sampleRate);
                cleanup(audioManager, micPolicy, playPolicy, injectTrack, playRecord);
                System.exit(0);
                return;
            }

            if (duplexSelfTest) {
                runDuplexSelfTest(context, audioManager, injectTrack, playRecord, sampleRate);
                cleanup(audioManager, micPolicy, playPolicy, injectTrack, playRecord);
                System.exit(0);
                return;
            }

            final Object micPolicyRef = micPolicy;
            final Object playPolicyRef = playPolicy;
            final AudioTrack trackRef = injectTrack;
            final AudioRecord playRecRef = playRecord;
            Runtime.getRuntime().addShutdownHook(new Thread(() -> cleanup(audioManager, micPolicyRef, playPolicyRef, trackRef, playRecRef)));

            final int micFrameBytes = (sampleRate / 100) * 2; // 10ms mono 16-bit PCM
            final int playRate = 16000;
            final int playFrameBytes = (playRate / 100) * 2; // 10ms mono 16-bit PCM @ playRate
            final int MIC_RING_MAX = 3; // 30ms bounded backlog
            final int PLAY_RING_MAX = 4; // 40ms bounded backlog
            final AtomicLong lastWriteMs = new AtomicLong(System.currentTimeMillis());
            final AtomicBoolean micConnected = new AtomicBoolean(false);
            final AtomicBoolean playConnected = new AtomicBoolean(false);
            final AtomicLong totalRxBytes = new AtomicLong(0);
            final AtomicInteger latestRxRms = new AtomicInteger(0);
            final AtomicInteger latestRxPeak = new AtomicInteger(0);
            final AtomicInteger latestPlayRms = new AtomicInteger(0);
            final ArrayDeque<byte[]> micRing = new ArrayDeque<>(MIC_RING_MAX + 1);
            final Object micRingLock = new Object();
            final AtomicLong micDropped = new AtomicLong(0);

            if (trackRef != null) {
                Thread injectorThread = new Thread(() -> {
                    byte[] silence = new byte[micFrameBytes];
                    while (!Thread.currentThread().isInterrupted()) {
                        try {
                            byte[] frame;
                            synchronized (micRingLock) {
                                if (micRing.isEmpty()) {
                                    micRingLock.wait(8);
                                }
                                frame = micRing.pollFirst();
                            }
                            long idleMs = System.currentTimeMillis() - lastWriteMs.get();
                            byte[] toWrite = (frame != null) ? frame : silence;
                            if (frame == null && (!micConnected.get() || idleMs >= 120)) {
                                latestRxRms.set(0);
                                latestRxPeak.set(0);
                            }
                            long t0 = System.nanoTime();
                            trackRef.write(toWrite, 0, toWrite.length, AudioTrack.WRITE_BLOCKING);
                            long elapsedMs = (System.nanoTime() - t0) / 1_000_000L;
                            if (elapsedMs > 80) {
                                synchronized (micRingLock) {
                                    while (micRing.size() > 1) {
                                        micRing.pollFirst();
                                        micDropped.incrementAndGet();
                                    }
                                }
                            }
                        } catch (InterruptedException e) {
                            break;
                        } catch (Throwable ignored) {
                        }
                    }
                }, "wasd-mic-injector");
                injectorThread.setDaemon(true);
                injectorThread.start();
            }

            final boolean hasDuplexPlay = duplexPlaybackReady && (playSocketName != null);
            final AtomicReference<OutputStream> playClientOut = new AtomicReference<>(null);
            final AtomicReference<LocalSocket> playClientSock = new AtomicReference<>(null);
            final Object playSockLock = new Object();
            final ArrayDeque<byte[]> playRing = new ArrayDeque<>(PLAY_RING_MAX + 1);
            final Object playRingLock = new Object();
            final AtomicLong playDropped = new AtomicLong(0);
            LocalServerSocket playServerSocket = null;

            if (hasDuplexPlay) {
                playServerSocket = new LocalServerSocket(playSocketName);
                final LocalServerSocket boundPlayServer = playServerSocket;
                Thread playAcceptThread = new Thread(() -> {
                    try {
                        while (!Thread.currentThread().isInterrupted()) {
                            LocalSocket client = boundPlayServer.accept();
                            try {
                                client.setSendBufferSize(8192);
                            } catch (Throwable ignored) {
                            }
                            synchronized (playRingLock) {
                                playRing.clear();
                                playRingLock.notifyAll();
                            }
                            synchronized (playSockLock) {
                                LocalSocket old = playClientSock.getAndSet(client);
                                if (old != null) {
                                    try {
                                        old.close();
                                    } catch (Throwable ignored) {
                                    }
                                }
                                try {
                                    playClientOut.set(client.getOutputStream());
                                    playConnected.set(true);
                                } catch (Throwable err) {
                                    playClientOut.set(null);
                                    playConnected.set(false);
                                }
                            }
                        }
                    } catch (Throwable err) {
                        if (!Thread.currentThread().isInterrupted()) {
                            System.err.println("WASD_PLAY_SERVER_ERR: " + err.getMessage());
                        }
                    }
                }, "wasd-play-server");
                playAcceptThread.setDaemon(true);
                playAcceptThread.start();

                Thread playReadThread = new Thread(() -> {
                    byte[] pcm = new byte[playFrameBytes];
                    while (!Thread.currentThread().isInterrupted()) {
                        try {
                            int n = playRecRef.read(pcm, 0, pcm.length, AudioRecord.READ_BLOCKING);
                            if (n <= 0) {
                                Thread.sleep(4);
                                continue;
                            }
                            updatePcmStats(pcm, n, latestPlayRms, null);
                            if (playConnected.get()) {
                                byte[] copy = Arrays.copyOf(pcm, n);
                                synchronized (playRingLock) {
                                    while (playRing.size() >= PLAY_RING_MAX) {
                                        playRing.pollFirst();
                                        playDropped.incrementAndGet();
                                    }
                                    playRing.addLast(copy);
                                    playRingLock.notify();
                                }
                            }
                        } catch (InterruptedException e) {
                            break;
                        } catch (Throwable err) {
                            System.err.println("WASD_PLAY_READ_WARN: " + err.getMessage());
                            try {
                                Thread.sleep(20);
                            } catch (InterruptedException ie) {
                                break;
                            }
                        }
                    }
                }, "wasd-play-reader");
                playReadThread.setDaemon(true);
                playReadThread.start();

                Thread playWriteThread = new Thread(() -> {
                    while (!Thread.currentThread().isInterrupted()) {
                        try {
                            byte[] frame;
                            synchronized (playRingLock) {
                                while (playRing.isEmpty()) {
                                    playRingLock.wait(25);
                                }
                                frame = playRing.pollFirst();
                            }
                            if (frame == null) continue;
                            OutputStream out = playClientOut.get();
                            if (out != null) {
                                try {
                                    out.write(frame, 0, frame.length);
                                } catch (Throwable writeErr) {
                                    synchronized (playSockLock) {
                                        if (playClientOut.get() == out) {
                                            playClientOut.set(null);
                                            playConnected.set(false);
                                            LocalSocket s = playClientSock.getAndSet(null);
                                            if (s != null) {
                                                try {
                                                    s.close();
                                                } catch (Throwable ignored) {
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        } catch (InterruptedException e) {
                            break;
                        } catch (Throwable ignored) {
                        }
                    }
                }, "wasd-play-writer");
                playWriteThread.setDaemon(true);
                playWriteThread.start();
            }

            final boolean finalDuplexPlay = hasDuplexPlay;
            Thread telemetry = new Thread(() -> {
                while (!Thread.currentThread().isInterrupted()) {
                    try {
                        Thread.sleep(500);
                        int activeRec = 0;
                        int submixActive = 0;
                        int audioMode = 0;
                        try {
                            audioMode = audioManager.getMode();
                        } catch (Throwable ignored) {
                        }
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
                        int micQ;
                        synchronized (micRingLock) {
                            micQ = micRing.size();
                        }
                        int playQ;
                        synchronized (playRingLock) {
                            playQ = playRing.size();
                        }
                        System.out.println(
                            "WASD_MIC_STATS connected=" + (micConnected.get() ? 1 : 0)
                            + " rxBytes=" + totalRxBytes.get()
                            + " rxRms=" + latestRxRms.get()
                            + " rxPeak=" + latestRxPeak.get()
                            + " activeRec=" + activeRec
                            + " submixActive=" + submixActive
                            + " audioMode=" + audioMode
                            + " duplexPlay=" + (finalDuplexPlay ? 1 : 0)
                            + " playConnected=" + (playConnected.get() ? 1 : 0)
                            + " playRms=" + latestPlayRms.get()
                            + " micQ=" + micQ
                            + " micDrop=" + micDropped.get()
                            + " playQ=" + playQ
                            + " playDrop=" + playDropped.get()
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

            try {
                if (micSocketName != null && trackRef != null) {
                    try (LocalServerSocket serverSocket = new LocalServerSocket(micSocketName)) {
                        System.out.println("WASD_MIC_READY sampleRate=" + sampleRate + " duplexPlayback=" + (hasDuplexPlay ? 1 : 0) + " playRate=" + playRate + " playCh=1");
                        System.out.flush();

                        while (true) {
                            try (LocalSocket client = serverSocket.accept()) {
                                try {
                                    client.setReceiveBufferSize(8192);
                                } catch (Throwable ignored) {
                                }
                                synchronized (micRingLock) {
                                    micRing.clear();
                                }
                                micConnected.set(true);
                                InputStream in = client.getInputStream();
                                byte[] pcm = new byte[micFrameBytes];
                                while (true) {
                                    int read = readFullyOrEof(in, pcm);
                                    if (read <= 0) break;
                                    byte[] frameCopy = Arrays.copyOf(pcm, read);
                                    synchronized (micRingLock) {
                                        while (micRing.size() >= MIC_RING_MAX) {
                                            micRing.pollFirst();
                                            micDropped.incrementAndGet();
                                        }
                                        micRing.addLast(frameCopy);
                                        micRingLock.notify();
                                    }
                                    lastWriteMs.set(System.currentTimeMillis());
                                    totalRxBytes.addAndGet(read);
                                    updatePcmStats(frameCopy, read, latestRxRms, latestRxPeak);
                                }
                            } catch (Throwable clientErr) {
                                System.err.println("WASD_MIC_CLIENT_WARN: " + clientErr.getMessage());
                            } finally {
                                micConnected.set(false);
                                synchronized (micRingLock) {
                                    micRing.clear();
                                }
                                latestRxRms.set(0);
                                latestRxPeak.set(0);
                            }
                        }
                    }
                } else {
                    System.out.println("WASD_MIC_READY sampleRate=" + sampleRate + " duplexPlayback=" + (hasDuplexPlay ? 1 : 0) + " playRate=" + playRate + " playCh=1");
                    System.out.flush();
                    while (true) {
                        Thread.sleep(1000);
                    }
                }
            } finally {
                if (playServerSocket != null) {
                    try {
                        playServerSocket.close();
                    } catch (Throwable ignored) {
                    }
                }
            }
        } catch (Throwable t) {
            t.printStackTrace(System.err);
            System.exit(10);
        } finally {
            cleanup(audioManager, micPolicy, playPolicy, injectTrack, playRecord);
        }
    }

    private static Object buildMicInjectorMix(int sampleRate) throws Exception {
        Class<?> mixingRuleClass = Class.forName("android.media.audiopolicy.AudioMixingRule");
        Class<?> mixingRuleBuilderClass = Class.forName("android.media.audiopolicy.AudioMixingRule$Builder");
        Class<?> audioMixBuilderClass = Class.forName("android.media.audiopolicy.AudioMix$Builder");

        int matchCapturePreset = getStaticInt(mixingRuleClass, "RULE_MATCH_ATTRIBUTE_CAPTURE_PRESET", 2);
        int mixRoleInjector = getStaticInt(mixingRuleClass, "MIX_ROLE_INJECTOR", 1);
        Object ruleBuilder = mixingRuleBuilderClass.getConstructor().newInstance();

        if (Build.VERSION.SDK_INT >= 33) {
            try {
                mixingRuleBuilderClass.getMethod("setTargetMixRole", int.class).invoke(ruleBuilder, mixRoleInjector);
            } catch (Throwable t) {
                System.err.println("WASD_MIC_WARN setTargetMixRole: " + t.getMessage());
            }
        }
        tryInvokeBool(mixingRuleBuilderClass, ruleBuilder, "voiceCommunicationCaptureAllowed", true);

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
        return audioMixBuilderClass.getMethod("build").invoke(mixBuilder);
    }

    private static Object buildPlaybackCaptureMix(int sampleRate, boolean excludeShellUid) throws Exception {
        Class<?> mixingRuleClass = Class.forName("android.media.audiopolicy.AudioMixingRule");
        Class<?> mixingRuleBuilderClass = Class.forName("android.media.audiopolicy.AudioMixingRule$Builder");
        Class<?> audioMixBuilderClass = Class.forName("android.media.audiopolicy.AudioMix$Builder");

        int matchUsage = getStaticInt(mixingRuleClass, "RULE_MATCH_ATTRIBUTE_USAGE", 1);
        int matchUid = getStaticInt(mixingRuleClass, "RULE_MATCH_UID", 4);
        int excludeUid = getStaticInt(mixingRuleClass, "RULE_EXCLUDE_UID", 32772);
        int mixRolePlayers = getStaticInt(mixingRuleClass, "MIX_ROLE_PLAYERS", 0);

        Object ruleBuilder = mixingRuleBuilderClass.getConstructor().newInstance();
        if (Build.VERSION.SDK_INT >= 33) {
            try {
                mixingRuleBuilderClass.getMethod("setTargetMixRole", int.class).invoke(ruleBuilder, mixRolePlayers);
            } catch (Throwable t) {
                System.err.println("WASD_PLAY_WARN setTargetMixRole: " + t.getMessage());
            }
        }
        tryInvokeBool(mixingRuleBuilderClass, ruleBuilder, "allowPrivilegedMediaPlaybackCapture", true);
        tryInvokeBool(mixingRuleBuilderClass, ruleBuilder, "allowPrivilegedPlaybackCapture", true);
        tryInvokeBool(mixingRuleBuilderClass, ruleBuilder, "voiceCommunicationCaptureAllowed", true);

        Method addMixRuleMethod = null;
        try {
            addMixRuleMethod = mixingRuleBuilderClass.getMethod("addMixRule", int.class, Object.class);
        } catch (NoSuchMethodException ignored) {
        }
        Method addRuleMethod = mixingRuleBuilderClass.getMethod("addRule", AudioAttributes.class, int.class);

        int[] usages = new int[]{
            AudioAttributes.USAGE_UNKNOWN,
            AudioAttributes.USAGE_MEDIA,
            AudioAttributes.USAGE_VOICE_COMMUNICATION,
            AudioAttributes.USAGE_VOICE_COMMUNICATION_SIGNALLING,
            AudioAttributes.USAGE_ASSISTANCE_SONIFICATION,
            AudioAttributes.USAGE_GAME,
            AudioAttributes.USAGE_ASSISTANT
        };

        for (int usage : usages) {
            AudioAttributes attrs = new AudioAttributes.Builder().setUsage(usage).build();
            if (addMixRuleMethod != null) {
                addMixRuleMethod.invoke(ruleBuilder, matchUsage, attrs);
            } else {
                addRuleMethod.invoke(ruleBuilder, attrs, matchUsage);
            }
        }

        if (excludeShellUid) {
            boolean excluded = false;
            if (addMixRuleMethod != null) {
                try {
                    addMixRuleMethod.invoke(ruleBuilder, excludeUid, Integer.valueOf(Process.SHELL_UID));
                    excluded = true;
                } catch (Throwable ignored) {
                }
            }
            if (!excluded) {
                try {
                    mixingRuleBuilderClass.getMethod("excludeMixRule", int.class, Object.class)
                        .invoke(ruleBuilder, matchUid, Integer.valueOf(Process.SHELL_UID));
                    excluded = true;
                } catch (Throwable ignored) {
                }
            }
            if (!excluded) {
                System.err.println("WASD_PLAY_WARN: Could not add RULE_EXCLUDE_UID for SHELL_UID");
            }
        }

        Object mixingRule = mixingRuleBuilderClass.getMethod("build").invoke(ruleBuilder);
        // Android 15 enforces max 16000Hz when voiceCommunicationCaptureAllowed(true) is active
        int playRate = 16000;
        AudioFormat format = new AudioFormat.Builder()
            .setEncoding(ENCODING_PCM_16BIT)
            .setSampleRate(playRate)
            .setChannelMask(AudioFormat.CHANNEL_IN_MONO)
            .build();

        Constructor<?> mixCtor = audioMixBuilderClass.getConstructor(mixingRuleClass);
        Object mixBuilder = mixCtor.newInstance(mixingRule);
        audioMixBuilderClass.getMethod("setFormat", AudioFormat.class).invoke(mixBuilder, format);
        audioMixBuilderClass.getMethod("setRouteFlags", int.class).invoke(mixBuilder, ROUTE_FLAG_LOOP_BACK);
        return audioMixBuilderClass.getMethod("build").invoke(mixBuilder);
    }

    private static AudioRecord createPlaybackRecord(
        Context shellCtx,
        Class<?> audioPolicyClass,
        Class<?> audioMixClass,
        Object policy,
        Object playMix,
        int playRate
    ) {
        try {
            String reg = (String) audioMixClass.getMethod("getRegistration").invoke(playMix);
            AudioFormat recFmt = new AudioFormat.Builder()
                .setEncoding(ENCODING_PCM_16BIT)
                .setSampleRate(playRate)
                .setChannelMask(AudioFormat.CHANNEL_IN_MONO)
                .build();
            AudioAttributes.Builder ab = new AudioAttributes.Builder();
            try {
                AudioAttributes.Builder.class.getMethod("setInternalCapturePreset", int.class)
                    .invoke(ab, MediaRecorder.AudioSource.REMOTE_SUBMIX);
            } catch (NoSuchMethodException e) {
                AudioAttributes.Builder.class.getMethod("setCapturePreset", int.class)
                    .invoke(ab, MediaRecorder.AudioSource.REMOTE_SUBMIX);
            }
            if (reg != null && !reg.isEmpty()) {
                String addrTag = reg.startsWith("addr=") ? reg : ("addr=" + reg);
                AudioAttributes.Builder.class.getMethod("addTag", String.class).invoke(ab, addrTag);
            }
            AudioAttributes attrs = ab.build();
            int minBuf = AudioRecord.getMinBufferSize(playRate, AudioFormat.CHANNEL_IN_MONO, ENCODING_PCM_16BIT);
            AudioRecord.Builder rb = new AudioRecord.Builder()
                .setAudioFormat(recFmt)
                .setBufferSizeInBytes(Math.max(minBuf * 2, 2560));
            AudioRecord.Builder.class.getMethod("setAudioAttributes", AudioAttributes.class).invoke(rb, attrs);
            if (Build.VERSION.SDK_INT >= 31) {
                rb.setContext(shellCtx);
            }
            return rb.build();
        } catch (Throwable t) {
            Throwable c = (t instanceof java.lang.reflect.InvocationTargetException && t.getCause() != null) ? t.getCause() : t;
            System.err.println("WASD_PLAY_WARN createPlaybackRecord: " + c);
            try {
                return (AudioRecord) audioPolicyClass.getMethod("createAudioRecordSink", audioMixClass).invoke(policy, playMix);
            } catch (Throwable t2) {
                return null;
            }
        }
    }

    private static Object buildPolicy(Context context, Object[] mixes) throws Exception {
        Class<?> audioMixClass = Class.forName("android.media.audiopolicy.AudioMix");
        Class<?> audioPolicyBuilderClass = Class.forName("android.media.audiopolicy.AudioPolicy$Builder");
        Object policyBuilder = audioPolicyBuilderClass.getConstructor(Context.class).newInstance(context);
        try {
            audioPolicyBuilderClass.getMethod("setLooper", Looper.class).invoke(policyBuilder, Looper.getMainLooper());
        } catch (Throwable ignored) {
        }
        Method addMix = audioPolicyBuilderClass.getMethod("addMix", audioMixClass);
        for (Object m : mixes) {
            if (m != null) {
                addMix.invoke(policyBuilder, m);
            }
        }
        return audioPolicyBuilderClass.getMethod("build").invoke(policyBuilder);
    }

    private static int registerPolicy(AudioManager audioManager, Class<?> audioPolicyClass, Object policy) throws Exception {
        try {
            Method regStatic = AudioManager.class.getDeclaredMethod("registerAudioPolicyStatic", audioPolicyClass);
            regStatic.setAccessible(true);
            return (Integer) regStatic.invoke(null, policy);
        } catch (NoSuchMethodException e) {
            Method reg = AudioManager.class.getMethod("registerAudioPolicy", audioPolicyClass);
            return (Integer) reg.invoke(audioManager, policy);
        }
    }

    private static void tryInvokeBool(Class<?> cls, Object instance, String method, boolean arg) {
        try {
            cls.getMethod(method, boolean.class).invoke(instance, arg);
        } catch (Throwable ignored) {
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
        if (peakOut != null) {
            peakOut.set(peak);
        }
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

    private static void runDuplexSelfTest(Context shellCtx, AudioManager am, AudioTrack injectTrack, AudioRecord playRecord, int sampleRate) throws Exception {
        int prevMode = am.getMode();
        am.setMode(AudioManager.MODE_IN_COMMUNICATION);
        try {
            am.setSpeakerphoneOn(true);
        } catch (Throwable ignored) {
        }

        AudioTrack commPlayer = null;
        try {
            // 1. Test Mic Injector while AudioMode == MODE_IN_COMMUNICATION + speakerphoneOn
            int recRate = 16000;
            int minBuf = AudioRecord.getMinBufferSize(recRate, AudioFormat.CHANNEL_IN_MONO, ENCODING_PCM_16BIT);
            AudioRecord.Builder rb = new AudioRecord.Builder()
                .setAudioSource(MediaRecorder.AudioSource.VOICE_COMMUNICATION)
                .setAudioFormat(new AudioFormat.Builder()
                    .setEncoding(ENCODING_PCM_16BIT)
                    .setSampleRate(recRate)
                    .setChannelMask(AudioFormat.CHANNEL_IN_MONO)
                    .build())
                .setBufferSizeInBytes(Math.max(minBuf * 4, 8192));
            if (Build.VERSION.SDK_INT >= 31) {
                rb.setContext(shellCtx);
            }
            AudioRecord micRec = rb.build();
            micRec.startRecording();

            final int micChunkBytes = (sampleRate / 50) * 2;
            final int micChunkSamples = micChunkBytes / 2;
            final boolean[] runningMic = new boolean[]{true};
            Thread micWriter = new Thread(() -> {
                byte[] buf = new byte[micChunkBytes];
                int idx = 0;
                while (runningMic[0]) {
                    for (int i = 0; i < micChunkSamples; i++) {
                        short val = (short) (Math.sin(2.0 * Math.PI * 440.0 * idx / sampleRate) * 18000);
                        buf[i * 2] = (byte) (val & 0xff);
                        buf[i * 2 + 1] = (byte) ((val >> 8) & 0xff);
                        idx++;
                    }
                    injectTrack.write(buf, 0, buf.length, AudioTrack.WRITE_BLOCKING);
                }
            });
            micWriter.start();

            Thread.sleep(300);
            short[] recBuf = new short[1600];
            double micMaxRms = 0;
            String micDevType = "null";
            for (int k = 0; k < 6; k++) {
                int n = micRec.read(recBuf, 0, recBuf.length);
                if (n > 0) {
                    if ("null".equals(micDevType) && micRec.getRoutedDevice() != null) {
                        micDevType = String.valueOf(micRec.getRoutedDevice().getType());
                    }
                    double sumSq = 0;
                    for (int i = 0; i < n; i++) sumSq += (double) recBuf[i] * recBuf[i];
                    micMaxRms = Math.max(micMaxRms, Math.sqrt(sumSq / n));
                }
            }
            runningMic[0] = false;
            micWriter.join(1000);
            micRec.stop();
            micRec.release();

            // 2. Test VOICE_COMMUNICATION playback capture under MODE_IN_COMMUNICATION + speakerphoneOn
            double playMaxRms = 0;
            int playState = (playRecord != null) ? playRecord.getRecordingState() : -1;
            if (playRecord != null && playState == AudioRecord.RECORDSTATE_RECORDING) {
                int outMin = AudioTrack.getMinBufferSize(sampleRate, AudioFormat.CHANNEL_OUT_STEREO, ENCODING_PCM_16BIT);
                commPlayer = new AudioTrack.Builder()
                    .setAudioAttributes(new AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION)
                        .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                        .build())
                    .setAudioFormat(new AudioFormat.Builder()
                        .setEncoding(ENCODING_PCM_16BIT)
                        .setSampleRate(sampleRate)
                        .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
                        .build())
                    .setTransferMode(AudioTrack.MODE_STREAM)
                    .setBufferSizeInBytes(Math.max(outMin * 2, 16384))
                    .build();
                commPlayer.play();

                final AudioTrack cp = commPlayer;
                final int playChunk = (sampleRate / 50) * 4;
                final boolean[] runningPlay = new boolean[]{true};
                Thread playWriter = new Thread(() -> {
                    byte[] buf = new byte[playChunk];
                    int idx = 0;
                    while (runningPlay[0]) {
                        for (int i = 0; i < playChunk / 4; i++) {
                            short v = (short) (Math.sin(2.0 * Math.PI * 660.0 * idx / sampleRate) * 16000);
                            buf[i * 4] = (byte) (v & 0xff);
                            buf[i * 4 + 1] = (byte) ((v >> 8) & 0xff);
                            buf[i * 4 + 2] = (byte) (v & 0xff);
                            buf[i * 4 + 3] = (byte) ((v >> 8) & 0xff);
                            idx++;
                        }
                        cp.write(buf, 0, buf.length, AudioTrack.WRITE_BLOCKING);
                    }
                });
                playWriter.start();
                Thread.sleep(250);
                byte[] pCap = new byte[playChunk];
                for (int k = 0; k < 8; k++) {
                    int n = playRecord.read(pCap, 0, pCap.length, AudioRecord.READ_BLOCKING);
                    if (n > 0) {
                        int samples = n / 2;
                        double sumSq = 0;
                        for (int i = 0; i < samples; i++) {
                            short s = (short) ((pCap[i * 2] & 0xff) | (pCap[i * 2 + 1] << 8));
                            sumSq += (double) s * s;
                        }
                        playMaxRms = Math.max(playMaxRms, Math.sqrt(sumSq / samples));
                    }
                }
                runningPlay[0] = false;
                playWriter.join(1000);
            }

            System.out.println("DUPLEX_SELFTEST micRms=" + Math.round(micMaxRms)
                + " micDevType=" + micDevType
                + " playRms=" + Math.round(playMaxRms)
                + " playState=" + playState
                + " audioMode=" + am.getMode());
            System.out.flush();
        } finally {
            if (commPlayer != null) {
                try {
                    commPlayer.stop();
                    commPlayer.release();
                } catch (Throwable ignored) {
                }
            }
            try {
                am.setSpeakerphoneOn(false);
            } catch (Throwable ignored) {
            }
            try {
                am.setMode(prevMode);
            } catch (Throwable ignored) {
            }
        }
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

    private static void cleanup(AudioManager am, Object micPolicy, Object playPolicy, AudioTrack track, AudioRecord playRecord) {
        try {
            if (track != null) {
                track.stop();
                track.release();
            }
        } catch (Throwable ignored) {
        }
        try {
            if (playRecord != null) {
                playRecord.stop();
                playRecord.release();
            }
        } catch (Throwable ignored) {
        }
        unregisterPolicy(am, micPolicy);
        unregisterPolicy(am, playPolicy);
    }

    private static void unregisterPolicy(AudioManager am, Object policy) {
        if (policy == null || am == null) return;
        try {
            Class<?> audioPolicyClass = Class.forName("android.media.audiopolicy.AudioPolicy");
            try {
                AudioManager.class.getMethod("unregisterAudioPolicy", audioPolicyClass).invoke(am, policy);
            } catch (NoSuchMethodException e) {
                AudioManager.class.getMethod("unregisterAudioPolicyAsync", audioPolicyClass).invoke(am, policy);
            }
        } catch (Throwable ignored) {
        }
    }
}
