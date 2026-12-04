use anyhow::{Context, Result};
use ffmpeg_sys_next as ff;
use parking_lot::Mutex;
use std::ffi::CString;
use std::path::{Path, PathBuf};
use std::ptr;

pub struct Mp4Recorder {
    inner: Mutex<Option<RecorderState>>,
}

struct RecorderState {
    output_path: PathBuf,
    fmt_ctx: *mut ff::AVFormatContext,
    video_stream: *mut ff::AVStream,
    audio_stream: *mut ff::AVStream,
    header_written: bool,
    saw_keyframe: bool,
    start_pts_us: Option<u64>,
    last_video_dts: i64,
    last_audio_dts: i64,
    pending_config: Option<Vec<u8>>,
    video_w: u32,
    video_h: u32,
    is_hevc: bool,
    has_audio: bool,
}

unsafe impl Send for RecorderState {}

impl Default for Mp4Recorder {
    fn default() -> Self {
        Self::new()
    }
}

impl Mp4Recorder {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(None),
        }
    }

    pub fn is_recording(&self) -> bool {
        self.inner.lock().is_some()
    }

    pub fn start(&self, output_path: &Path, width: u32, height: u32, is_hevc: bool, has_audio: bool) -> Result<()> {
        let mut guard = self.inner.lock();
        if guard.is_some() {
            return Ok(());
        }
        if let Some(parent) = output_path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let path_c = CString::new(output_path.to_string_lossy().as_bytes())?;
        let fmt_name = CString::new("mp4")?;
        let mut fmt_ctx: *mut ff::AVFormatContext = ptr::null_mut();

        unsafe {
            let ret = ff::avformat_alloc_output_context2(
                &mut fmt_ctx,
                ptr::null_mut(),
                fmt_name.as_ptr(),
                path_c.as_ptr(),
            );
            if ret < 0 || fmt_ctx.is_null() {
                anyhow::bail!("avformat_alloc_output_context2 failed: {ret}");
            }

            let v_stream = ff::avformat_new_stream(fmt_ctx, ptr::null());
            if v_stream.is_null() {
                ff::avformat_free_context(fmt_ctx);
                anyhow::bail!("Failed creating MP4 video stream");
            }
            let vp = (*v_stream).codecpar;
            (*vp).codec_type = ff::AVMediaType::AVMEDIA_TYPE_VIDEO;
            (*vp).codec_id = if is_hevc {
                ff::AVCodecID::AV_CODEC_ID_HEVC
            } else {
                ff::AVCodecID::AV_CODEC_ID_H264
            };
            (*vp).width = width.max(2) as i32;
            (*vp).height = height.max(2) as i32;
            (*v_stream).time_base = ff::AVRational { num: 1, den: 1_000_000 };

            let mut a_stream: *mut ff::AVStream = ptr::null_mut();
            if has_audio {
                a_stream = ff::avformat_new_stream(fmt_ctx, ptr::null());
                if !a_stream.is_null() {
                    let ap = (*a_stream).codecpar;
                    (*ap).codec_type = ff::AVMediaType::AVMEDIA_TYPE_AUDIO;
                    (*ap).codec_id = ff::AVCodecID::AV_CODEC_ID_OPUS;
                    (*ap).sample_rate = 48000;
                    ff::av_channel_layout_default(&mut (*ap).ch_layout, 2);
                    (*a_stream).time_base = ff::AVRational { num: 1, den: 1_000_000 };
                }
            }

            if ff::avio_open(&mut (*fmt_ctx).pb, path_c.as_ptr(), ff::AVIO_FLAG_WRITE) < 0 {
                ff::avformat_free_context(fmt_ctx);
                anyhow::bail!("avio_open failed for {}", output_path.display());
            }

            *guard = Some(RecorderState {
                output_path: output_path.to_path_buf(),
                fmt_ctx,
                video_stream: v_stream,
                audio_stream: a_stream,
                header_written: false,
                saw_keyframe: false,
                start_pts_us: None,
                last_video_dts: -1,
                last_audio_dts: -1,
                pending_config: None,
                video_w: width,
                video_h: height,
                is_hevc,
                has_audio,
            });
        }
        Ok(())
    }

    pub fn write_video(&self, payload: &[u8], is_config: bool, is_keyframe: bool, pts_us: u64) {
        let mut guard = self.inner.lock();
        let Some(st) = guard.as_mut() else {
            return;
        };

        if is_config {
            st.pending_config = Some(payload.to_vec());
            unsafe {
                let vp = (*st.video_stream).codecpar;
                if (*vp).extradata.is_null() && !payload.is_empty() {
                    let extra = ff::av_malloc(payload.len() + ff::AV_INPUT_BUFFER_PADDING_SIZE as usize) as *mut u8;
                    if !extra.is_null() {
                        ptr::copy_nonoverlapping(payload.as_ptr(), extra, payload.len());
                        ptr::write_bytes(extra.add(payload.len()), 0, ff::AV_INPUT_BUFFER_PADDING_SIZE as usize);
                        (*vp).extradata = extra;
                        (*vp).extradata_size = payload.len() as i32;
                    }
                }
            }
            return;
        }

        if !st.header_written {
            if !is_keyframe {
                return;
            }
            unsafe {
                if ff::avformat_write_header(st.fmt_ctx, ptr::null_mut()) < 0 {
                    return;
                }
            }
            st.header_written = true;
            st.saw_keyframe = true;
        }

        if !st.saw_keyframe && !is_keyframe {
            return;
        }

        let mut merged: Option<Vec<u8>> = None;
        let data = if is_keyframe {
            if let Some(cfg) = st.pending_config.take() {
                let mut v = Vec::with_capacity(cfg.len() + payload.len());
                v.extend_from_slice(&cfg);
                v.extend_from_slice(payload);
                merged = Some(v);
                merged.as_deref().unwrap()
            } else {
                payload
            }
        } else {
            payload
        };

        let base = *st.start_pts_us.get_or_insert(pts_us);
        let mut ts = pts_us.saturating_sub(base) as i64;
        if ts <= st.last_video_dts {
            ts = st.last_video_dts + 1;
        }
        st.last_video_dts = ts;

        unsafe {
            let pkt = ff::av_packet_alloc();
            if pkt.is_null() {
                return;
            }
            if ff::av_new_packet(pkt, data.len() as i32) >= 0 {
                ptr::copy_nonoverlapping(data.as_ptr(), (*pkt).data, data.len());
                (*pkt).stream_index = (*st.video_stream).index;
                (*pkt).pts = ts;
                (*pkt).dts = ts;
                if is_keyframe {
                    (*pkt).flags |= ff::AV_PKT_FLAG_KEY;
                }
                let _ = ff::av_interleaved_write_frame(st.fmt_ctx, pkt);
            }
            let mut p = pkt;
            ff::av_packet_free(&mut p);
        }
    }

    pub fn write_audio(&self, payload: &[u8], is_config: bool, pts_us: u64) {
        let mut guard = self.inner.lock();
        let Some(st) = guard.as_mut() else {
            return;
        };
        if !st.has_audio || st.audio_stream.is_null() {
            return;
        }

        if is_config {
            unsafe {
                let ap = (*st.audio_stream).codecpar;
                if (*ap).extradata.is_null() && !payload.is_empty() {
                    let extra = ff::av_malloc(payload.len() + ff::AV_INPUT_BUFFER_PADDING_SIZE as usize) as *mut u8;
                    if !extra.is_null() {
                        ptr::copy_nonoverlapping(payload.as_ptr(), extra, payload.len());
                        ptr::write_bytes(extra.add(payload.len()), 0, ff::AV_INPUT_BUFFER_PADDING_SIZE as usize);
                        (*ap).extradata = extra;
                        (*ap).extradata_size = payload.len() as i32;
                    }
                }
            }
            return;
        }

        if !st.header_written {
            return;
        }

        let base = *st.start_pts_us.get_or_insert(pts_us);
        let mut ts = pts_us.saturating_sub(base) as i64;
        if ts <= st.last_audio_dts {
            ts = st.last_audio_dts + 1;
        }
        st.last_audio_dts = ts;

        unsafe {
            let pkt = ff::av_packet_alloc();
            if pkt.is_null() {
                return;
            }
            if ff::av_new_packet(pkt, payload.len() as i32) >= 0 {
                ptr::copy_nonoverlapping(payload.as_ptr(), (*pkt).data, payload.len());
                (*pkt).stream_index = (*st.audio_stream).index;
                (*pkt).pts = ts;
                (*pkt).dts = ts;
                let _ = ff::av_interleaved_write_frame(st.fmt_ctx, pkt);
            }
            let mut p = pkt;
            ff::av_packet_free(&mut p);
        }
    }

    pub fn stop(&self) -> Result<Option<PathBuf>> {
        let mut guard = self.inner.lock();
        let Some(st) = guard.take() else {
            return Ok(None);
        };
        unsafe {
            if st.header_written {
                let _ = ff::av_write_trailer(st.fmt_ctx);
            }
            if !(*st.fmt_ctx).pb.is_null() {
                ff::avio_closep(&mut (*st.fmt_ctx).pb);
            }
            ff::avformat_free_context(st.fmt_ctx);
        }
        let _ = (st.video_w, st.video_h, st.is_hevc);
        Ok(Some(st.output_path))
    }
}
