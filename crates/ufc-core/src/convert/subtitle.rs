//! Subtitle routes (SRT, WebVTT, ASS/SSA, SBV) through a common cue model.
//! Timing and text are preserved; styling (ASS styles, VTT cue settings and
//! inline override tags) is not carried across formats.

use super::Ctx;
use crate::engines::EngineKind;
use crate::error::{Result, UfcError};
use crate::route::{Fidelity, Route, RouteBuilder, Validation};
use std::path::Path;

const FORMATS: &[&str] = &["srt", "vtt", "ass", "sbv"];

#[derive(Debug, Clone, PartialEq)]
pub struct Cue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

pub fn register(routes: &mut Vec<Route>) {
    for &from in FORMATS {
        for &to in FORMATS {
            if from == to {
                continue;
            }
            let fid = if from == "ass" || from == "vtt" {
                Fidelity::Partial
            } else {
                Fidelity::Lossless
            };
            routes.push(
                RouteBuilder::new(from, to, EngineKind::Builtin, convert)
                    .describe(format!(
                        "Converts {from} subtitles to {to}. Cue timing and text are kept{}.",
                        if fid == Fidelity::Partial {
                            "; styling, positioning and inline formatting tags are dropped"
                        } else {
                            ""
                        }
                    ))
                    .fidelity(fid)
                    .validate(Validation::SubtitleParse)
                    .fixture(from)
                    .cost(2)
                    .build(),
            );
        }
    }
}

fn parse_ts(s: &str) -> Option<u64> {
    // Accepts H:MM:SS.mmm, HH:MM:SS,mmm, MM:SS.mmm and ASS H:MM:SS.cc
    let s = s.trim();
    let (main, frac) = match s.rfind(['.', ',']) {
        Some(i) => (&s[..i], &s[i + 1..]),
        None => (s, "0"),
    };
    let parts: Vec<&str> = main.split(':').collect();
    let (h, m, sec) = match parts.as_slice() {
        [h, m, s] => (
            h.parse::<u64>().ok()?,
            m.parse::<u64>().ok()?,
            s.parse::<u64>().ok()?,
        ),
        [m, s] => (0, m.parse::<u64>().ok()?, s.parse::<u64>().ok()?),
        _ => return None,
    };
    if m >= 60 || sec >= 60 || frac.is_empty() || !frac.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let ms = match frac.len() {
        1 => frac.parse::<u64>().ok()? * 100,
        2 => frac.parse::<u64>().ok()? * 10,
        _ => frac[..3].parse::<u64>().ok()?,
    };
    Some(((h * 60 + m) * 60 + sec) * 1000 + ms)
}

fn fmt_ts(ms: u64, sep: char, hour_digits: usize, frac_digits: usize) -> String {
    let h = ms / 3_600_000;
    let m = (ms / 60_000) % 60;
    let s = (ms / 1000) % 60;
    let f = ms % 1000;
    let frac = if frac_digits == 2 {
        format!("{:02}", f / 10)
    } else {
        format!("{f:03}")
    };
    format!("{h:0hour_digits$}:{m:02}:{s:02}{sep}{frac}")
}

fn strip_tags(s: &str) -> String {
    let mut out = String::new();
    let mut depth_brace = 0;
    let mut in_angle = false;
    for c in s.chars() {
        match c {
            '{' => depth_brace += 1,
            '}' if depth_brace > 0 => depth_brace -= 1,
            '<' if depth_brace == 0 => in_angle = true,
            '>' if in_angle => in_angle = false,
            _ if depth_brace == 0 && !in_angle => out.push(c),
            _ => {}
        }
    }
    out
}

pub fn parse(fmt: &str, text: &str) -> Result<Vec<Cue>> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut cues = Vec::new();
    match fmt {
        "srt" | "vtt" => {
            for block in text.split("\n\n") {
                let lines: Vec<&str> = block
                    .lines()
                    .filter(|l| !l.trim().is_empty() || false)
                    .collect();
                let Some(ti) = lines.iter().position(|l| l.contains("-->")) else {
                    continue;
                };
                let (a, b) = lines[ti].split_once("-->").unwrap();
                let b = b.split_whitespace().next().unwrap_or("");
                let (Some(start), Some(end)) = (parse_ts(a), parse_ts(b)) else {
                    return Err(UfcError::invalid(format!("bad timing line: {}", lines[ti])));
                };
                let body: Vec<String> = lines[ti + 1..]
                    .iter()
                    .map(|l| {
                        if fmt == "vtt" {
                            strip_tags(l)
                        } else {
                            l.to_string()
                        }
                    })
                    .collect();
                cues.push(Cue {
                    start_ms: start,
                    end_ms: end,
                    text: body.join("\n"),
                });
            }
        }
        "sbv" => {
            for block in text.split("\n\n") {
                let mut lines = block.lines().filter(|l| !l.trim().is_empty());
                let Some(t) = lines.next() else { continue };
                let Some((a, b)) = t.split_once(',') else {
                    return Err(UfcError::invalid(format!("bad SBV timing line: {t}")));
                };
                let (Some(start), Some(end)) = (parse_ts(a), parse_ts(b)) else {
                    return Err(UfcError::invalid(format!("bad SBV timing line: {t}")));
                };
                cues.push(Cue {
                    start_ms: start,
                    end_ms: end,
                    text: lines.collect::<Vec<_>>().join("\n"),
                });
            }
        }
        "ass" => {
            let mut fields: Vec<String> = vec![];
            let mut in_events = false;
            for line in text.lines() {
                let l = line.trim();
                if l.starts_with('[') {
                    in_events = l.eq_ignore_ascii_case("[events]");
                    continue;
                }
                if !in_events {
                    continue;
                }
                if let Some(f) = l.strip_prefix("Format:") {
                    fields = f
                        .split(',')
                        .map(|s| s.trim().to_ascii_lowercase())
                        .collect();
                } else if let Some(d) = l.strip_prefix("Dialogue:") {
                    if fields.is_empty() {
                        fields = "layer,start,end,style,name,marginl,marginr,marginv,effect,text"
                            .split(',')
                            .map(String::from)
                            .collect();
                    }
                    let parts: Vec<&str> = d.splitn(fields.len(), ',').collect();
                    let get = |n: &str| {
                        fields
                            .iter()
                            .position(|f| f == n)
                            .and_then(|i| parts.get(i))
                            .map(|s| s.trim())
                    };
                    let (Some(s), Some(e), Some(t)) = (
                        get("start"),
                        get("end"),
                        fields
                            .iter()
                            .position(|f| f == "text")
                            .and_then(|i| parts.get(i)),
                    ) else {
                        continue;
                    };
                    let (Some(start), Some(end)) = (parse_ts(s), parse_ts(e)) else {
                        return Err(UfcError::invalid(format!("bad ASS timing: {l}")));
                    };
                    let body = strip_tags(t)
                        .replace("\\N", "\n")
                        .replace("\\n", "\n")
                        .replace("\\h", " ");
                    cues.push(Cue {
                        start_ms: start,
                        end_ms: end,
                        text: body,
                    });
                }
            }
        }
        _ => {
            return Err(UfcError::unsupported(format!(
                "{fmt} is not a subtitle format"
            )));
        }
    }
    if cues.is_empty() {
        return Err(UfcError::invalid("no subtitle cues found"));
    }
    Ok(cues)
}

pub fn write(fmt: &str, cues: &[Cue]) -> String {
    let mut s = String::new();
    match fmt {
        "srt" => {
            for (i, c) in cues.iter().enumerate() {
                s.push_str(&format!(
                    "{}\n{} --> {}\n{}\n\n",
                    i + 1,
                    fmt_ts(c.start_ms, ',', 2, 3),
                    fmt_ts(c.end_ms, ',', 2, 3),
                    c.text
                ));
            }
        }
        "vtt" => {
            s.push_str("WEBVTT\n\n");
            for c in cues {
                // "-->" is forbidden inside a WebVTT cue payload.
                s.push_str(&format!(
                    "{} --> {}\n{}\n\n",
                    fmt_ts(c.start_ms, '.', 2, 3),
                    fmt_ts(c.end_ms, '.', 2, 3),
                    c.text.replace("-->", "->")
                ));
            }
        }
        "sbv" => {
            for c in cues {
                s.push_str(&format!(
                    "{},{}\n{}\n\n",
                    fmt_ts(c.start_ms, '.', 1, 3),
                    fmt_ts(c.end_ms, '.', 1, 3),
                    c.text
                ));
            }
        }
        "ass" => {
            s.push_str("[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\nWrapStyle: 0\n\n");
            s.push_str("[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n");
            s.push_str("Style: Default,Arial,64,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,3,1,2,60,60,50,1\n\n");
            s.push_str("[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n");
            for c in cues {
                let text = c
                    .text
                    .replace('{', "(")
                    .replace('}', ")")
                    .replace('\n', "\\N");
                s.push_str(&format!(
                    "Dialogue: 0,{},{},Default,,0,0,0,,{}\n",
                    fmt_ts(c.start_ms, '.', 1, 2),
                    fmt_ts(c.end_ms, '.', 1, 2),
                    text
                ));
            }
        }
        _ => {}
    }
    s
}

fn convert(ctx: &Ctx) -> Result<()> {
    let text = ctx.read_input_text()?;
    let cues = parse(ctx.route.from, &text)?;
    ctx.write_output(write(ctx.route.to, &cues).as_bytes())
}

pub fn validate_subtitle(fmt: &str, path: &Path) -> Result<()> {
    let s = std::fs::read_to_string(path)
        .map_err(|_| UfcError::validation("subtitle output is not UTF-8"))?;
    parse(fmt, &s)
        .map(|_| ())
        .map_err(|e| UfcError::validation(format!("subtitle output did not parse: {}", e.message)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_all_formats() {
        let cues = vec![
            Cue {
                start_ms: 1_000,
                end_ms: 2_500,
                text: "Hello".into(),
            },
            Cue {
                start_ms: 3_723_450,
                end_ms: 3_725_000,
                text: "Two\nlines".into(),
            },
        ];
        for f in FORMATS {
            let back = parse(f, &write(f, &cues)).unwrap();
            // ASS stores centiseconds.
            assert_eq!(back.len(), 2, "{f}");
            assert_eq!(back[1].text, "Two\nlines", "{f}");
            assert_eq!(back[0].start_ms, 1000, "{f}");
        }
    }

    #[test]
    fn vtt_tags_stripped() {
        let c = parse(
            "vtt",
            "WEBVTT\n\n00:01.000 --> 00:02.000 align:start\n<b>Bold</b> text\n",
        )
        .unwrap();
        assert_eq!(c[0].text, "Bold text");
        assert_eq!(c[0].start_ms, 1000);
    }
}
