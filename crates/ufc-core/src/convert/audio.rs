//! Built-in audio routes: decode with Symphonia (pure Rust), write WAV with
//! hound or FLAC with flacenc. Streaming: memory use does not grow with
//! the length of the file.

use super::Ctx;
use crate::engines::EngineKind;
use crate::error::{Result, UfcError};
use crate::route::{Fidelity, OptionSpec, Route, RouteBuilder, Validation};
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// Inputs Symphonia decodes in-process.
pub const DECODE: &[&str] = &["wav", "flac", "mp3", "ogg", "aiff", "aac", "m4a"];
pub const ENCODE: &[&str] = &["wav", "flac"];

pub fn register(routes: &mut Vec<Route>) {
    for &from in DECODE {
        for &to in ENCODE {
            if from == to {
                continue;
            }
            let lossy_src = matches!(from, "mp3" | "ogg" | "aac" | "m4a");
            let desc = if lossy_src {
                format!(
                    "Decodes {from} to PCM and stores it as {to}. Output is a lossless copy of the decoded audio; it cannot restore quality lost by the original lossy encoding."
                )
            } else {
                format!("Decodes {from} PCM and stores it losslessly as {to} (24-bit maximum).")
            };
            routes.push(
                RouteBuilder::new(from, to, EngineKind::Builtin, convert)
                    .describe(desc)
                    .fidelity(Fidelity::Lossless)
                    .options(vec![
                        OptionSpec::choice(
                            "bit_depth",
                            "Bit depth",
                            &["auto", "16", "24"],
                            "auto",
                            "auto keeps the source depth (16 or 24 bit)",
                        )
                        .advanced(),
                    ])
                    .validate(Validation::AudioDecode)
                    .fixture(from)
                    .cost(if to == "flac" { 6 } else { 3 })
                    .build(),
            );
        }
    }
}

pub struct Decoded {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn symphonia::core::codecs::audio::AudioDecoder>,
    track_id: u32,
    pub channels: usize,
    pub rate: u32,
    pub source_bits: Option<u32>,
    pub frames_hint: Option<u64>,
    pending: Vec<i32>,
    pos: usize,
    scratch: Vec<i32>,
    done: bool,
}

pub fn open(path: &Path, ext_hint: Option<&str>) -> Result<Decoded> {
    let file = std::fs::File::open(path).map_err(|e| UfcError::io_at(path, e))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(e) = ext_hint {
        hint.with_extension(match e {
            "aiff" => "aiff",
            "m4a" => "m4a",
            other => other,
        });
    }
    let format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| UfcError::invalid(format!("could not read audio container: {e}")))?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| UfcError::invalid("no audio track"))?;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or_else(|| UfcError::invalid("audio track has no codec parameters"))?
        .clone();
    let decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default())
        .map_err(|e| {
            UfcError::unsupported(format!(
                "audio codec not supported by the built-in decoder: {e}"
            ))
        })?;
    let channels = params.channels.as_ref().map(|c| c.count()).unwrap_or(0);
    let rate = params.sample_rate.unwrap_or(0);
    let frames_hint = track.num_frames;
    let track_id = track.id;
    Ok(Decoded {
        format,
        decoder,
        track_id,
        channels,
        rate,
        source_bits: params.bits_per_sample,
        frames_hint,
        pending: Vec::new(),
        pos: 0,
        scratch: Vec::new(),
        done: false,
    })
}

impl Decoded {
    /// Next chunk of interleaved full-scale i32 samples; empty at end of stream.
    pub fn next_chunk(&mut self) -> Result<&[i32]> {
        loop {
            if self.done {
                return Ok(&[]);
            }
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => {
                    self.done = true;
                    return Ok(&[]);
                }
                Err(symphonia::core::errors::Error::IoError(e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    self.done = true;
                    return Ok(&[]);
                }
                Err(e) => return Err(UfcError::invalid(format!("audio stream error: {e}"))),
            };
            if packet.track_id != self.track_id {
                continue;
            }
            match self.decoder.decode(&packet) {
                Ok(buf) => {
                    let spec = buf.spec();
                    if self.channels == 0 {
                        self.channels = spec.channels().count();
                    }
                    if self.rate == 0 {
                        self.rate = spec.rate();
                    }
                    if spec.channels().count() != self.channels {
                        return Err(UfcError::unsupported(
                            "channel layout changes mid-stream are not supported",
                        ));
                    }
                    self.scratch.resize(buf.samples_interleaved(), 0);
                    buf.copy_to_slice_interleaved(&mut self.scratch);
                    if self.scratch.is_empty() {
                        continue;
                    }
                    return Ok(&self.scratch);
                }
                Err(symphonia::core::errors::Error::DecodeError(_)) => continue,
                Err(e) => return Err(UfcError::invalid(format!("audio decode error: {e}"))),
            }
        }
    }

    /// Fill `out` with up to `frames` frames, converted to `bits`. Returns frames read.
    fn read_frames(&mut self, frames: usize, bits: u32, out: &mut Vec<i32>) -> Result<usize> {
        out.clear();
        let want = frames * self.channels;
        while out.len() < want {
            if self.pos >= self.pending.len() {
                let chunk = self.next_chunk()?.to_vec();
                if chunk.is_empty() {
                    break;
                }
                self.pending = chunk;
                self.pos = 0;
            }
            let take = (want - out.len()).min(self.pending.len() - self.pos);
            let shift = 32 - bits;
            out.extend(
                self.pending[self.pos..self.pos + take]
                    .iter()
                    .map(|s| s >> shift),
            );
            self.pos += take;
        }
        Ok(out.len() / self.channels.max(1))
    }
}

fn output_bits(ctx: &Ctx, src: Option<u32>) -> u32 {
    match ctx.opt("bit_depth") {
        "16" => 16,
        "24" => 24,
        _ => match src {
            Some(b) if b > 16 => 24,
            _ => 16,
        },
    }
}

fn convert(ctx: &Ctx) -> Result<()> {
    let mut dec = open(ctx.input, Some(ctx.route.from))?;
    // Prime the decoder so channels/rate are known even if the container omits them.
    let first = dec.next_chunk()?.to_vec();
    dec.pending = first;
    dec.pos = 0;
    if dec.channels == 0 || dec.rate == 0 {
        return Err(UfcError::invalid("audio has no channels or sample rate"));
    }
    if dec.channels > 8 {
        return Err(UfcError::unsupported("more than 8 audio channels"));
    }
    let bits = output_bits(ctx, dec.source_bits);
    match ctx.route.to {
        "wav" => write_wav(ctx, &mut dec, bits),
        "flac" => write_flac(ctx, &mut dec, bits),
        _ => Err(UfcError::unsupported("unsupported audio output")),
    }
}

fn report(ctx: &Ctx, done: u64, total: Option<u64>) {
    (ctx.progress)(
        total
            .filter(|t| *t > 0)
            .map(|t| (done as f64 / t as f64).min(1.0) as f32),
    );
}

/// Write interleaved samples as WAV, streaming.
pub fn write_wav_stream(
    out: &Path,
    channels: u16,
    rate: u32,
    bits: u16,
    mut next: impl FnMut(&mut Vec<i32>) -> Result<usize>,
    cancel: &crate::jobs::CancelToken,
) -> Result<()> {
    let spec = hound::WavSpec {
        channels,
        sample_rate: rate,
        bits_per_sample: bits,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(out, spec)
        .map_err(|e| UfcError::internal(format!("WAV writer: {e}")))?;
    let mut buf = Vec::new();
    loop {
        if cancel.is_cancelled() {
            return Err(UfcError::cancelled());
        }
        let n = next(&mut buf)?;
        if n == 0 {
            break;
        }
        for &s in &buf {
            w.write_sample(s)
                .map_err(|e| UfcError::internal(format!("WAV write: {e}")))?;
        }
    }
    w.finalize()
        .map_err(|e| UfcError::internal(format!("WAV finalize: {e}")))
}

fn write_wav(ctx: &Ctx, dec: &mut Decoded, bits: u32) -> Result<()> {
    let total = dec.frames_hint;
    let mut done = 0u64;
    let (ch, rate) = (dec.channels as u16, dec.rate);
    write_wav_stream(
        ctx.output,
        ch,
        rate,
        bits as u16,
        |buf| {
            let n = dec.read_frames(8192, bits, buf)?;
            done += n as u64;
            report(ctx, done, total);
            Ok(n)
        },
        ctx.cancel,
    )
}

/// Write interleaved samples as FLAC frame by frame; STREAMINFO is patched at the end.
pub fn write_flac_stream(
    out: &Path,
    channels: usize,
    rate: u32,
    bits: u32,
    mut next: impl FnMut(usize, &mut Vec<i32>) -> Result<usize>,
    cancel: &crate::jobs::CancelToken,
) -> Result<()> {
    use flacenc::component::{BitRepr, StreamInfo};
    use flacenc::error::Verify;
    use flacenc::source::{Context, Fill, FrameBuf};
    let config = flacenc::config::Encoder::default()
        .into_verified()
        .map_err(|e| UfcError::internal(format!("FLAC config: {e:?}")))?;
    let block = config.block_size;
    let mut info = StreamInfo::new(rate as usize, channels, bits as usize)
        .map_err(|e| UfcError::unsupported(format!("FLAC cannot store this audio: {e:?}")))?;
    info.set_block_sizes(block, block)
        .map_err(|e| UfcError::internal(format!("{e:?}")))?;
    let mut fb = (
        FrameBuf::with_size(channels, block).map_err(|e| UfcError::internal(format!("{e:?}")))?,
        Context::new(bits as usize, channels),
    );
    let file = std::fs::File::create(out).map_err(|e| UfcError::io_at(out, e))?;
    let mut w = std::io::BufWriter::new(file);
    let header_len = write_flac_header(&mut w, &info)?;
    let mut samples = Vec::new();
    let mut frame_no = 0usize;
    let mut min_frame = u32::MAX;
    let mut max_frame = 0u32;
    loop {
        if cancel.is_cancelled() {
            return Err(UfcError::cancelled());
        }
        let n = next(block, &mut samples)?;
        if n == 0 {
            break;
        }
        if n < block {
            fb.0.resize(n);
        }
        fb.fill_interleaved(&samples)
            .map_err(|e| UfcError::internal(format!("{e:?}")))?;
        let frame = flacenc::encode_fixed_size_frame(&config, &fb.0, frame_no, &info)
            .map_err(|e| UfcError::internal(format!("FLAC encode: {e:?}")))?;
        let mut sink = flacenc::bitsink::ByteSink::new();
        frame
            .write(&mut sink)
            .map_err(|e| UfcError::internal(format!("FLAC write: {e:?}")))?;
        let bytes = sink.as_slice();
        min_frame = min_frame.min(bytes.len() as u32);
        max_frame = max_frame.max(bytes.len() as u32);
        w.write_all(bytes).map_err(|e| UfcError::io_at(out, e))?;
        frame_no += 1;
        if n < block {
            break;
        }
    }
    info.set_md5_digest(&fb.1.md5_digest());
    info.set_total_samples(fb.1.total_samples());
    if frame_no > 0 {
        let _ = info.set_frame_sizes(min_frame as usize, max_frame as usize);
    }
    let mut file = w
        .into_inner()
        .map_err(|e| UfcError::io_at(out, e.into_error()))?;
    file.seek(SeekFrom::Start(0))
        .map_err(|e| UfcError::io_at(out, e))?;
    let again = write_flac_header(&mut file, &info)?;
    debug_assert_eq!(again, header_len);
    file.flush().map_err(|e| UfcError::io_at(out, e))?;
    Ok(())
}

fn write_flac_header(w: &mut impl Write, info: &flacenc::component::StreamInfo) -> Result<usize> {
    use flacenc::component::BitRepr;
    let mut sink = flacenc::bitsink::ByteSink::new();
    info.write(&mut sink)
        .map_err(|e| UfcError::internal(format!("{e:?}")))?;
    let body = sink.as_slice();
    let mut hdr = Vec::with_capacity(8 + body.len());
    hdr.extend_from_slice(b"fLaC");
    // Last-metadata-block flag + type 0 (STREAMINFO), 24-bit length.
    hdr.push(0x80);
    let len = body.len() as u32;
    hdr.extend_from_slice(&len.to_be_bytes()[1..]);
    hdr.extend_from_slice(body);
    w.write_all(&hdr)
        .map_err(|e| UfcError::internal(e.to_string()))?;
    Ok(hdr.len())
}

fn write_flac(ctx: &Ctx, dec: &mut Decoded, bits: u32) -> Result<()> {
    let total = dec.frames_hint;
    let mut done = 0u64;
    let (ch, rate) = (dec.channels, dec.rate);
    write_flac_stream(
        ctx.output,
        ch,
        rate,
        bits,
        |block, buf| {
            let n = dec.read_frames(block, bits, buf)?;
            done += n as u64;
            report(ctx, done, total);
            Ok(n)
        },
        ctx.cancel,
    )
}

/// Validation: the file must decode to at least one sample.
pub fn validate_decodes(path: &Path) -> Result<()> {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    let mut dec = open(path, ext.as_deref()).map_err(|e| UfcError::validation(e.message))?;
    let mut total = 0usize;
    for _ in 0..64 {
        let n = dec
            .next_chunk()
            .map_err(|e| UfcError::validation(e.message))?
            .len();
        if n == 0 {
            break;
        }
        total += n;
    }
    if total == 0 {
        return Err(UfcError::validation("audio output contains no samples"));
    }
    Ok(())
}
