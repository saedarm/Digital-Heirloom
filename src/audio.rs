//! Audio editing with ffmpeg, and the time math that keeps cues in sync.
//!
//! Each story keeps its uploaded recordings untouched ("sources"). They're
//! joined into one "original" file. Cuts and cleanup are applied to the
//! original to make the file the family hears. Cue times are stored against
//! the original, so changing the cuts later never knocks the cues out of sync.

use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::Command;

/// Length of the crossfade at each cut, in seconds.
pub const XFADE: f64 = 0.03;
/// Kept pieces shorter than this are dropped (they'd just be a click).
const MIN_PIECE: f64 = 0.15;

pub fn probe_duration(path: &Path) -> Result<f64> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"])
        .arg(path)
        .output()
        .context("couldn't run ffprobe; is ffmpeg installed?")?;
    let s = String::from_utf8_lossy(&out.stdout);
    s.trim().parse::<f64>().with_context(|| format!("ffprobe gave no duration for {}", path.display()))
}

/// The parts of the original that survive the cuts.
pub fn keep_segments(duration: f64, cuts: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut cuts: Vec<(f64, f64)> = cuts
        .iter()
        .map(|&(a, b)| (a.min(b).max(0.0), a.max(b).min(duration)))
        .filter(|(a, b)| b > a)
        .collect();
    cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut keeps = vec![];
    let mut pos = 0.0;
    for (a, b) in cuts {
        if a > pos {
            keeps.push((pos, a));
        }
        pos = pos.max(b);
    }
    if duration > pos {
        keeps.push((pos, duration));
    }
    keeps.retain(|(a, b)| b - a >= MIN_PIECE);
    keeps
}

/// Where each kept piece starts in the edited audio.
fn offsets(keeps: &[(f64, f64)]) -> Vec<f64> {
    let xf = if keeps.len() > 1 { XFADE } else { 0.0 };
    let mut out = Vec::with_capacity(keeps.len());
    let mut acc = 0.0;
    for (i, (a, b)) in keeps.iter().enumerate() {
        out.push(acc);
        acc += (b - a) - if i + 1 < keeps.len() { xf } else { 0.0 };
    }
    out
}

/// Original time -> edited time. A time inside a cut lands where the next piece starts.
pub fn to_edited(t: f64, keeps: &[(f64, f64)]) -> f64 {
    let offs = offsets(keeps);
    for (i, &(a, b)) in keeps.iter().enumerate() {
        if t < a {
            return offs[i];
        }
        if t <= b {
            return offs[i] + (t - a);
        }
    }
    keeps.last().map(|&(a, b)| offs[keeps.len() - 1] + (b - a)).unwrap_or(t)
}

/// Edited time -> original time.
pub fn to_original(r: f64, keeps: &[(f64, f64)]) -> f64 {
    let offs = offsets(keeps);
    for (i, &(a, b)) in keeps.iter().enumerate().rev() {
        if r >= offs[i] {
            return a + (r - offs[i]).min(b - a);
        }
    }
    keeps.first().map(|k| k.0).unwrap_or(r)
}

fn run_ffmpeg(args: &[String]) -> Result<()> {
    let out = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .output()
        .context("couldn't run ffmpeg; is it installed?")?;
    if !out.status.success() {
        bail!("ffmpeg failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

const FORMAT: &str = "aformat=sample_rates=48000:channel_layouts=mono";
const ENCODE: [&str; 4] = ["-c:a", "aac", "-b:a", "160k"];

/// Join several recordings end to end into one file.
pub fn join_sources(sources: &[&Path], out: &Path) -> Result<()> {
    let mut args = vec![];
    let mut graph = String::new();
    for (i, s) in sources.iter().enumerate() {
        args.push("-i".to_string());
        args.push(s.display().to_string());
        graph.push_str(&format!("[{i}:a]{FORMAT}[a{i}];"));
    }
    for i in 0..sources.len() {
        graph.push_str(&format!("[a{i}]"));
    }
    graph.push_str(&format!("concat=n={}:v=0:a=1[out]", sources.len()));
    args.extend(["-filter_complex".into(), graph, "-map".into(), "[out]".into()]);
    args.extend(ENCODE.iter().map(|s| s.to_string()));
    args.push(out.display().to_string());
    run_ffmpeg(&args)
}

/// Apply cuts (with short crossfades) and optional cleanup to the original.
///
/// Cleanup = rumble filter + gentle noise reduction + even loudness. It's
/// deliberately mild so Grammy still sounds like Grammy.
pub fn render(original: &Path, keeps: &[(f64, f64)], cleanup: bool, out: &Path) -> Result<()> {
    if keeps.is_empty() {
        bail!("those cuts would remove the whole recording");
    }
    let n = keeps.len();
    let mut g = format!("[0:a]{FORMAT},asplit={n}");
    for i in 0..n {
        g.push_str(&format!("[s{i}]"));
    }
    g.push(';');
    for (i, (a, b)) in keeps.iter().enumerate() {
        g.push_str(&format!("[s{i}]atrim=start={a:.3}:end={b:.3},asetpts=PTS-STARTPTS[k{i}];"));
    }
    let mut last = "k0".to_string();
    for i in 1..n {
        let next = format!("x{i}");
        g.push_str(&format!("[{last}][k{i}]acrossfade=d={XFADE}:c1=tri:c2=tri[{next}];"));
        last = next;
    }
    let post = if cleanup {
        "highpass=f=70,afftdn=nf=-25,loudnorm=I=-16:TP=-1.5:LRA=11"
    } else {
        "anull"
    };
    g.push_str(&format!("[{last}]{post}[out]"));

    let mut args: Vec<String> = vec!["-i".into(), original.display().to_string()];
    args.extend(["-filter_complex".into(), g, "-map".into(), "[out]".into()]);
    args.extend(ENCODE.iter().map(|s| s.to_string()));
    args.push(out.display().to_string());
    run_ffmpeg(&args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_and_mapping_round_trip() {
        let keeps = keep_segments(60.0, &[(10.0, 15.0), (30.0, 32.0)]);
        assert_eq!(keeps, vec![(0.0, 10.0), (15.0, 30.0), (32.0, 60.0)]);
        // Before the first cut: unchanged.
        assert_eq!(to_edited(5.0, &keeps), 5.0);
        // After one cut: shifted by 5s minus one crossfade.
        assert!((to_edited(20.0, &keeps) - (15.0 - XFADE)).abs() < 1e-9);
        // Inside a cut: snaps to where the next piece starts.
        assert!((to_edited(12.0, &keeps) - (10.0 - XFADE)).abs() < 1e-9);
        for t in [1.0, 16.0, 29.0, 33.0, 59.0] {
            assert!((to_original(to_edited(t, &keeps), &keeps) - t).abs() < 1e-9, "t={t}");
        }
    }

    #[test]
    fn overlapping_and_reversed_cuts_merge() {
        let keeps = keep_segments(20.0, &[(8.0, 5.0), (6.0, 10.0), (19.95, 25.0)]);
        assert_eq!(keeps, vec![(0.0, 5.0), (10.0, 19.95)]);
    }
}
