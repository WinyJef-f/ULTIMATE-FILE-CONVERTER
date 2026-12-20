//! FFmpeg sidecar routes: audio/video transcoding, audio extraction, frame
//! extraction and animated GIF. FFmpeg is always invoked with an explicit
//! argv, `-nostdin`, and a `file`-only protocol whitelist (no network fetches
//! from playlists or crafted inputs).

use super::Ctx;
use crate::engines::{EngineKind, process};
use crate::error::{Result, UfcError};
use crate::route::{Fidelity, OptionSpec, Route, RouteBuilder, Validation};
use std::ffi::OsString;
use std::sync::{Arc, Mutex};

pub const AUDIO: &[&str] = &["wav", "flac", "mp3", "aac", "m4a", "ogg", "opus", "aiff"];
pub const VIDEO: &[&str] = &["mp4", "mkv", "mov", "webm", "avi", "ts", "mpeg"];

fn lossless_audio(f: &str) -> bool {
    matches!(f, "wav" | "flac" | "aiff")
}

fn audio_options(to: &str) -> Vec<OptionSpec> {
    let mut o = Vec::new();
    if !lossless_audio(to) {
        let def = match to {
            "opus" => 128,
            "aac" | "m4a" => 192,
            _ => 192,
        };
        o.push(OptionSpec::int(
            "bitrate",
            "Bitrate (kbit/s)",
            32,
            512,
            def,
            "Target audio bitrate",
        ));
    }
    o.push(
        OptionSpec::choice(
            "sample_rate",
            "Sample rate",
            &["source", "22050", "44100", "48000", "96000"],
            "source",
            "Resample the audio",
        )
        .advanced(),
    );
    o.push(
        OptionSpec::choice(
            "channels",
            "Channels",
            &["source", "1", "2"],
            "source",
            "Downmix to mono or stereo",
        )
        .advanced(),
    );
    o.push(
        OptionSpec::boolean(
            "strip_metadata",
            "Strip metadata",
            false,
            "Remove tags such as title and artist",
        )
        .advanced(),
    );
    o
}

fn video_options() -> Vec<OptionSpec> {
    vec![
        OptionSpec::int(
            "quality",
            "Quality (CRF)",
            0,
            51,
            23,
            "Lower is better quality and larger files (x264/VP9 CRF)",
        ),
        OptionSpec::choice(
            "preset",
            "Encoder preset",
            &[
                "ultrafast",
                "veryfast",
                "fast",
                "medium",
                "slow",
                "veryslow",
            ],
            "medium",
            "Speed/size trade-off for H.264",
        )
        .advanced(),
        OptionSpec::int(
            "max_height",
            "Max height",
            0,
            4320,
            0,
            "Downscale to at most this height (0 = keep)",
        )
        .advanced(),
        OptionSpec::int(
            "audio_bitrate",
            "Audio bitrate (kbit/s)",
            32,
            512,
            160,
            "Audio bitrate",
        )
        .advanced(),
        OptionSpec::boolean(
            "remux",
            "Copy streams (no re-encode)",
            false,
            "Fast and lossless when the codecs fit the target container; fails otherwise",
        )
        .advanced(),
        OptionSpec::boolean(
            "strip_metadata",
            "Strip metadata",
            false,
            "Remove container metadata",
        )
        .advanced(),
    ]
}

pub fn register(routes: &mut Vec<Route>) {
    // Audio ↔ audio (pairs the built-in engine already covers are left to it).
    for &from in AUDIO {
        for &to in AUDIO {
            if from == to
                || (super::audio::DECODE.contains(&from) && super::audio::ENCODE.contains(&to))
            {
                continue;
            }
            // Writing a lossless format adds no further loss, whatever the source.
            let fidelity = if lossless_audio(to) {
                Fidelity::Lossless
            } else {
                Fidelity::Lossy
            };
            routes.push(
                RouteBuilder::new(from, to, EngineKind::Ffmpeg, convert_audio)
                    .describe(format!(
                        "Transcodes {from} audio to {to} with FFmpeg{}.",
                        codec_note(to)
                    ))
                    .fidelity(fidelity)
                    .options(audio_options(to))
                    .validate(Validation::AudioDecode)
                    .fixture(from)
                    .cost(12)
                    .build(),
            );
        }
    }
    // Video ↔ video.
    for &from in VIDEO {
        for &to in VIDEO {
            if from == to {
                continue;
            }
            routes.push(
                RouteBuilder::new(from, to, EngineKind::Ffmpeg, convert_video)
                    .describe(format!(
                        "Re-encodes video into {to} ({}). First video stream and all audio streams are kept; subtitles and attachments are not.",
                        video_codec_note(to)
                    ))
                    .fidelity(Fidelity::Lossy)
                    .options(video_options())
                    .validate(Validation::MediaProbe)
                    .fixture(from)
                    .cost(40)
                    .build(),
            );
        }
        // Video → audio extraction.
        for &to in AUDIO {
            routes.push(
                RouteBuilder::new(from, to, EngineKind::Ffmpeg, convert_audio)
                    .describe(format!(
                        "Extracts the first audio track and encodes it as {to}{}.",
                        codec_note(to)
                    ))
                    .fidelity(Fidelity::Partial)
                    .options(audio_options(to))
                    .validate(Validation::AudioDecode)
                    .fixture(from)
                    .cost(15)
                    .build(),
            );
        }
        // Video → still frame.
        for to in ["png", "jpeg"] {
            routes.push(
                RouteBuilder::new(from, to, EngineKind::Ffmpeg, convert_frame)
                    .describe(format!(
                        "Extracts a single frame as {to} (default: the first frame)."
                    ))
                    .fidelity(Fidelity::Partial)
                    .options(vec![OptionSpec::float(
                        "at",
                        "Time (seconds)",
                        0.0,
                        360_000.0,
                        0.0,
                        "Timestamp of the frame",
                    )])
                    .validate(Validation::ImageDecode)
                    .fixture(from)
                    .cost(10)
                    .build(),
            );
        }
        // Video → animated GIF.
        routes.push(
            RouteBuilder::new(from, "gif", EngineKind::Ffmpeg, convert_to_gif)
                .describe("Converts the video to an animated GIF with an optimised 256-colour palette. Audio is dropped.")
                .fidelity(Fidelity::Lossy)
                .options(vec![
                    OptionSpec::int("fps", "Frames per second", 1, 50, 12, "GIF frame rate"),
                    OptionSpec::int("width", "Width", 16, 3840, 480, "Output width in pixels (height keeps aspect)"),
                    OptionSpec::float("duration", "Max duration (s)", 0.0, 3600.0, 0.0, "Limit length (0 = whole video)").advanced(),
                ])
                .validate(Validation::ImageDecode)
                .fixture(from)
                .cost(30)
                .build(),
        );
        // Animated GIF → video.
        routes.push(
            RouteBuilder::new("gif", from, EngineKind::Ffmpeg, convert_video)
                .describe(format!(
                    "Converts an animated GIF into a {from} video ({}).",
                    video_codec_note(from)
                ))
                .fidelity(Fidelity::Lossy)
                .options(video_options())
                .validate(Validation::MediaProbe)
                .fixture("gif")
                .cost(30)
                .build(),
        );
    }
}

fn codec_note(to: &str) -> &'static str {
    match to {
        "mp3" => " (LAME MP3)",
        "aac" => " (AAC in ADTS)",
        "m4a" => " (AAC in MP4)",
        "ogg" => " (Vorbis)",
        "opus" => " (Opus in Ogg)",
        "wav" => " (16-bit PCM)",
        "aiff" => " (16-bit PCM)",
        "flac" => " (FLAC, lossless)",
        _ => "",
    }
}

fn video_codec_note(to: &str) -> &'static str {
    match to {
        "mp4" | "mov" | "mkv" | "ts" => "H.264 video + AAC audio",
        "webm" => "VP9 video (AV1 where the FFmpeg build has no VP9) + Opus audio",
        "avi" => "MPEG-4 Part 2 video + MP3 audio",
        "mpeg" => "MPEG-2 video + MP2 audio",
        _ => "",
    }
}

fn muxer(to: &str) -> &'static str {
    match to {
        "wav" => "wav",
        "flac" => "flac",
        "mp3" => "mp3",
        "aac" => "adts",
        "m4a" => "ipod",
        "ogg" => "ogg",
        "opus" => "opus",
        "aiff" => "aiff",
        "mp4" => "mp4",
        "mkv" => "matroska",
        "mov" => "mov",
        "webm" => "webm",
        "avi" => "avi",
        "ts" => "mpegts",
        "mpeg" => "vob",
        "gif" => "gif",
        _ => "image2",
    }
}

fn pick(ctx: &Ctx, choices: &[&'static str]) -> Result<&'static str> {
    choices
        .iter()
        .copied()
        .find(|c| ctx.engines.has_ffmpeg_encoder(c))
        .ok_or_else(|| {
            UfcError::dependency(format!(
                "the FFmpeg build lacks the required encoder ({})",
                choices.join(" or ")
            ))
        })
}

fn audio_codec_args(ctx: &Ctx, to: &str, bitrate_key: &str) -> Result<Vec<String>> {
    let br = format!("{}k", ctx.opt_i64(bitrate_key).max(32));
    Ok(match to {
        "wav" => vec!["-c:a".into(), "pcm_s16le".into()],
        "aiff" => vec!["-c:a".into(), "pcm_s16be".into()],
        "flac" => vec!["-c:a".into(), "flac".into()],
        "mp3" => vec![
            "-c:a".into(),
            pick(ctx, &["libmp3lame"])?.into(),
            "-b:a".into(),
            br,
        ],
        "aac" | "m4a" => vec![
            "-c:a".into(),
            pick(ctx, &["aac", "libfdk_aac"])?.into(),
            "-b:a".into(),
            br,
        ],
        "ogg" => {
            // Vorbis rejects fixed bitrates its encoder cannot reach at low sample
            // rates; use the equivalent VBR quality level, which adapts.
            let kbps = ctx.opt_i64(bitrate_key);
            let q = [
                (64, 0),
                (80, 1),
                (96, 2),
                (112, 3),
                (128, 4),
                (160, 5),
                (192, 6),
                (224, 7),
                (256, 8),
                (320, 9),
            ]
            .iter()
            .rev()
            .find(|(b, _)| kbps >= *b)
            .map_or(0, |(_, q)| *q);
            vec![
                "-c:a".into(),
                pick(ctx, &["libvorbis", "vorbis"])?.into(),
                "-q:a".into(),
                q.to_string(),
                "-strict".into(),
                "-2".into(),
            ]
        }
        "opus" => {
            let mut v = vec![
                "-c:a".into(),
                pick(ctx, &["libopus", "opus"])?.into(),
                "-b:a".into(),
                br,
            ];
            v.extend(["-strict".into(), "-2".into()]);
            v
        }
        _ => return Err(UfcError::unsupported(format!("no audio codec for {to}"))),
    })
}

struct FfJob {
    args: Vec<OsString>,
}

impl FfJob {
    fn new(ctx: &Ctx) -> Self {
        let mut args: Vec<OsString> = [
            "-hide_banner",
            "-nostdin",
            "-y",
            "-protocol_whitelist",
            "file,pipe",
        ]
        .iter()
        .map(OsString::from)
        .collect();
        args.push("-i".into());
        args.push(ctx.input.as_os_str().into());
        Self { args }
    }
    fn push(&mut self, a: impl Into<OsString>) -> &mut Self {
        self.args.push(a.into());
        self
    }
    fn extend<I: IntoIterator<Item = S>, S: Into<OsString>>(&mut self, it: I) -> &mut Self {
        self.args.extend(it.into_iter().map(Into::into));
        self
    }
    fn run(self, ctx: &Ctx, to: &str) -> Result<()> {
        self.run_info(ctx, to).map(|_| ())
    }
    fn run_info(mut self, ctx: &Ctx, to: &str) -> Result<FfInfo> {
        self.extend(["-progress", "pipe:1", "-nostats", "-f", muxer(to)]);
        self.push(ctx.output.as_os_str());
        run_ffmpeg_info(ctx, &self.args)
    }
}

/// Facts about the input that FFmpeg reports on stderr while converting.
#[derive(Debug, Default, Clone, Copy)]
struct FfInfo {
    /// Sample rate of the first input audio stream.
    input_sample_rate: Option<u32>,
}

/// `Stream #0:0: Audio: pcm_s16le ([1][0][0][0] / 0x0001), 22050 Hz, stereo, …`
fn parse_audio_rate(line: &str) -> Option<u32> {
    let rest = line.trim_start().strip_prefix("Stream #0:")?;
    let audio = rest.split_once(": Audio: ")?.1;
    audio
        .split(", ")
        .find_map(|f| f.strip_suffix(" Hz")?.trim().parse().ok())
}

pub fn run_ffmpeg(ctx: &Ctx, args: &[OsString]) -> Result<()> {
    run_ffmpeg_info(ctx, args).map(|_| ())
}

fn run_ffmpeg_info(ctx: &Ctx, args: &[OsString]) -> Result<FfInfo> {
    let ff = ctx
        .engines
        .path(EngineKind::Ffmpeg)
        .ok_or_else(|| UfcError::dependency("FFmpeg is not available (see `ufc doctor`)"))?;
    let duration: Arc<Mutex<Option<f64>>> = Arc::new(Mutex::new(None));
    let d2 = duration.clone();
    let info = Arc::new(Mutex::new(FfInfo::default()));
    let info2 = info.clone();
    // Input streams are printed before "Output #0"; ignore the output section.
    let in_output = std::sync::atomic::AtomicBool::new(false);
    process::run_engine(
        ff,
        args,
        ctx.work_dir,
        ctx.cancel,
        |line| {
            if let Some(us) = line
                .strip_prefix("out_time_us=")
                .or_else(|| line.strip_prefix("out_time_ms="))
            {
                if let (Ok(us), Some(total)) = (us.trim().parse::<f64>(), *duration.lock().unwrap())
                    && total > 0.0
                {
                    (ctx.progress)(Some(((us / 1e6) / total).clamp(0.0, 1.0) as f32));
                }
            } else if line == "progress=end" {
                (ctx.progress)(Some(1.0));
            }
        },
        move |line| {
            use std::sync::atomic::Ordering::Relaxed;
            if line.starts_with("Output #") {
                in_output.store(true, Relaxed);
            } else if !in_output.load(Relaxed)
                && let Some(hz) = parse_audio_rate(line)
            {
                info2.lock().unwrap().input_sample_rate.get_or_insert(hz);
            }
            if let Some(rest) = line.trim_start().strip_prefix("Duration: ")
                && let Some(t) = rest.split(',').next()
                && let Some(secs) = parse_hms(t.trim())
            {
                let mut d = d2.lock().unwrap();
                if d.is_none() {
                    *d = Some(secs);
                }
            }
        },
    )?;
    Ok(*info.lock().unwrap())
}

fn parse_hms(t: &str) -> Option<f64> {
    let mut parts = t.split(':');
    let h: f64 = parts.next()?.parse().ok()?;
    let m: f64 = parts.next()?.parse().ok()?;
    let s: f64 = parts.next()?.parse().ok()?;
    Some(h * 3600.0 + m * 60.0 + s)
}

fn common_audio_filters(ctx: &Ctx, job: &mut FfJob) {
    if ctx.route.option("sample_rate").is_some() && ctx.opt("sample_rate") != "source" {
        job.extend(["-ar", ctx.opt("sample_rate")]);
    }
    if ctx.route.option("channels").is_some() && ctx.opt("channels") != "source" {
        job.extend(["-ac", ctx.opt("channels")]);
    }
    if ctx.opt_bool("strip_metadata") {
        job.extend(["-map_metadata", "-1"]);
    }
}

fn convert_audio(ctx: &Ctx) -> Result<()> {
    let to = ctx.route.to;
    let mut job = FfJob::new(ctx);
    job.extend(["-map", "0:a:0", "-vn", "-sn", "-dn"]);
    let codec = audio_codec_args(ctx, to, "bitrate")?;
    job.extend(codec);
    common_audio_filters(ctx, &mut job);
    let info = job.run_info(ctx, to)?;
    if to == "mp3" {
        let rate = match ctx.opt("sample_rate") {
            "source" | "" => info.input_sample_rate,
            r => r.parse().ok(),
        };
        let asked = ctx.opt_i64("bitrate");
        // MPEG-2/2.5 Layer III (sample rates below 32 kHz) tops out at 160 kbit/s.
        if let Some(hz) = rate
            && hz < 32_000
            && asked > 160
        {
            ctx.warn(format!(
                "MP3 at {hz} Hz is limited to 160 kbit/s; encoded at 160 kbit/s instead of {asked} (choose a 44100 or 48000 Hz sample rate for higher bitrates)"
            ));
        }
    }
    Ok(())
}

fn video_codec_args(ctx: &Ctx, to: &str) -> Result<Vec<String>> {
    let crf = ctx.opt_i64("quality").clamp(0, 51).to_string();
    let abr = format!("{}k", ctx.opt_i64("audio_bitrate").max(32));
    let mut v: Vec<String> = Vec::new();
    match to {
        "mp4" | "mov" | "mkv" | "ts" => {
            let enc = pick(ctx, &["libx264", "libopenh264", "mpeg4"])?;
            v.extend(["-c:v".into(), enc.into()]);
            if enc == "libx264" {
                v.extend([
                    "-crf".into(),
                    crf,
                    "-preset".into(),
                    ctx.opt("preset").into(),
                ]);
            } else {
                v.extend(["-q:v".into(), "4".into()]);
            }
            v.extend(["-pix_fmt".into(), "yuv420p".into()]);
            if to == "mp4" || to == "mov" {
                v.extend(["-movflags".into(), "+faststart".into()]);
            }
            v.extend([
                "-c:a".into(),
                pick(ctx, &["aac"])?.into(),
                "-b:a".into(),
                abr,
            ]);
        }
        "webm" => {
            // VP9 first; AV1 is the WebM fallback for FFmpeg builds without
            // libvpx (the pinned Windows ARM64 build has none).
            let enc = pick(ctx, &["libvpx-vp9", "libvpx", "libsvtav1", "librav1e"])?;
            let q = ctx.opt_i64("quality");
            v.extend(["-c:v".into(), enc.into()]);
            match enc {
                "libvpx-vp9" | "libvpx" => v.extend([
                    "-crf".into(),
                    (q + 8).clamp(4, 63).to_string(),
                    "-b:v".into(),
                    "0".into(),
                    "-row-mt".into(),
                    "1".into(),
                    "-deadline".into(),
                    "good".into(),
                    "-cpu-used".into(),
                    "4".into(),
                ]),
                "libsvtav1" => v.extend([
                    "-crf".into(),
                    (q + 12).clamp(1, 63).to_string(),
                    "-preset".into(),
                    "8".into(),
                ]),
                _ => v.extend([
                    "-qp".into(),
                    ((q + 12) * 4).clamp(1, 255).to_string(),
                    "-speed".into(),
                    "8".into(),
                ]),
            }
            if enc != "libvpx-vp9" {
                let codec = if enc == "libvpx" { "VP8" } else { "AV1" };
                ctx.warn(format!(
                    "video encoded as {codec}: this FFmpeg build has no VP9 encoder \
                     (WebM {codec} plays in current browsers and VLC; some older devices only play VP9)"
                ));
            }
            // Explicit: FFmpeg 9 otherwise picks gbrap for RGBA sources
            // (e.g. GIF), which libvpx-vp9 rejects as non-standard.
            v.extend(["-pix_fmt".into(), "yuv420p".into()]);
            v.extend([
                "-c:a".into(),
                pick(ctx, &["libopus", "libvorbis"])?.into(),
                "-b:a".into(),
                abr,
            ]);
        }
        "avi" => {
            v.extend([
                "-c:v".into(),
                "mpeg4".into(),
                "-q:v".into(),
                "4".into(),
                "-tag:v".into(),
                "xvid".into(),
            ]);
            v.extend([
                "-c:a".into(),
                pick(ctx, &["libmp3lame", "mp2"])?.into(),
                "-b:a".into(),
                abr,
            ]);
        }
        "mpeg" => {
            v.extend([
                "-c:v".into(),
                "mpeg2video".into(),
                "-q:v".into(),
                "4".into(),
                "-pix_fmt".into(),
                "yuv420p".into(),
            ]);
            v.extend(["-c:a".into(), "mp2".into(), "-b:a".into(), "192k".into()]);
        }
        _ => return Err(UfcError::unsupported(format!("no video codec for {to}"))),
    }
    Ok(v)
}

fn convert_video(ctx: &Ctx) -> Result<()> {
    let to = ctx.route.to;
    let mut job = FfJob::new(ctx);
    job.extend(["-map", "0:v:0", "-map", "0:a?", "-sn", "-dn"]);
    if ctx.opt_bool("remux") {
        job.extend(["-c", "copy"]);
    } else {
        let codec = video_codec_args(ctx, to)?;
        // SVT-AV1 before 2.0 refuses frames under 64 px on either side:
        // scale tiny sources up (aspect kept; a no-op from 64 px up).
        let min64 = if codec.iter().any(|a| a == "libsvtav1") {
            "scale='ceil(iw*max(1,64/min(iw,ih))/2)*2':'ceil(ih*max(1,64/min(iw,ih))/2)*2':flags=lanczos,"
        } else {
            ""
        };
        job.extend(codec);
        // Even dimensions are required by yuv420p encoders; optional downscale.
        let mh = ctx.opt_i64("max_height");
        let vf = if mh > 0 {
            format!(
                "{min64}scale=-2:'min({mh},ih)':flags=lanczos,scale=trunc(iw/2)*2:trunc(ih/2)*2"
            )
        } else {
            format!("{min64}scale=trunc(iw/2)*2:trunc(ih/2)*2")
        };
        job.extend(["-vf", vf.as_str()]);
    }
    if ctx.opt_bool("strip_metadata") {
        job.extend(["-map_metadata", "-1"]);
    }
    job.run(ctx, to)
}

fn convert_frame(ctx: &Ctx) -> Result<()> {
    let at = ctx.opt_f64("at").max(0.0);
    let ff = ctx
        .engines
        .path(EngineKind::Ffmpeg)
        .ok_or_else(|| UfcError::dependency("FFmpeg is not available"))?;
    let _ = ff;
    let mut args: Vec<OsString> = [
        "-hide_banner",
        "-nostdin",
        "-y",
        "-protocol_whitelist",
        "file,pipe",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    if at > 0.0 {
        args.extend(["-ss".into(), format!("{at}").into()]);
    }
    args.extend(["-i".into(), ctx.input.as_os_str().into()]);
    args.extend(
        ["-map", "0:v:0", "-frames:v", "1", "-update", "1"]
            .iter()
            .map(OsString::from),
    );
    if ctx.route.to == "jpeg" {
        args.extend(
            ["-q:v", "2", "-c:v", "mjpeg", "-pix_fmt", "yuvj444p"]
                .iter()
                .map(OsString::from),
        );
    } else {
        args.extend(["-c:v", "png"].iter().map(OsString::from));
    }
    args.extend(["-f", "image2"].iter().map(OsString::from));
    args.push(ctx.output.as_os_str().into());
    run_ffmpeg(ctx, &args)?;
    if std::fs::metadata(ctx.output).map(|m| m.len()).unwrap_or(0) == 0 {
        return Err(UfcError::invalid(format!(
            "no frame at {at} s (is the timestamp past the end?)"
        )));
    }
    Ok(())
}

fn convert_to_gif(ctx: &Ctx) -> Result<()> {
    let fps = ctx.opt_i64("fps").clamp(1, 50);
    let width = ctx.opt_i64("width").clamp(16, 3840);
    let mut job = FfJob::new(ctx);
    let dur = ctx.opt_f64("duration");
    if dur > 0.0 {
        job.extend(["-t".to_string(), format!("{dur}")]);
    }
    let vf = format!(
        "fps={fps},scale={width}:-1:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=5"
    );
    job.extend(["-map", "0:v:0", "-an", "-sn", "-vf"]);
    job.push(vf);
    job.extend(["-loop", "0"]);
    job.run(ctx, "gif")
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_input_audio_rate() {
        let l = "  Stream #0:0: Audio: pcm_s16le ([1][0][0][0] / 0x0001), 22050 Hz, stereo, s16, 705 kb/s";
        assert_eq!(super::parse_audio_rate(l), Some(22050));
        let v = "  Stream #0:0[0x1](und): Video: h264 (High), yuv420p, 64x48, 25 fps";
        assert_eq!(super::parse_audio_rate(v), None);
        let a =
            "  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 48000 Hz, stereo, fltp";
        assert_eq!(super::parse_audio_rate(a), Some(48000));
    }
}
