//! How long a clip runs, and its times as they are typed and shown.

use overseer_core::Clip;

/// Seconds as a clock, 70.5 as 1:10.5, the way a video player shows them.
/// Rounded to a tenth first, so 59.96 is 1:00 and never 0:60.
pub(super) fn clock(seconds: f64) -> String {
    let tenths = (seconds.max(0.0) * 10.0).round();
    let minutes = (tenths / 600.0).floor();
    let rest = (tenths - minutes * 600.0) / 10.0;
    if rest.fract() == 0.0 {
        format!("{minutes}:{rest:02}")
    } else {
        format!("{minutes}:{rest:04.1}")
    }
}

/// A typed time as seconds: 75, 75.5, 1:15, 1:15.5 or 1:01:15. Only the last
/// part may have a fraction, the same as the backend reads it.
pub(super) fn seconds(text: &str) -> Option<f64> {
    let parts: Vec<&str> = text.trim().split(':').collect();
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    let last = parts.len() - 1;
    let mut total = 0.0;
    for (at, part) in parts.iter().enumerate() {
        let whole = part.chars().all(|c| c.is_ascii_digit());
        let fraction = at == last
            && part.split_once('.').is_some_and(|(a, b)| {
                !a.is_empty()
                    && !b.is_empty()
                    && (a.to_owned() + b).chars().all(|c| c.is_ascii_digit())
            });
        if part.is_empty() || !(whole || fraction) {
            return None;
        }
        total = total * 60.0 + part.parse::<f64>().ok()?;
    }
    Some(total)
}

pub(super) const fn uncut(clip: &Clip) -> bool {
    clip.file.is_none() && clip.failed.is_none()
}

/// How long the clip on disk runs, which is still the old one after a cut
/// that failed.
pub(super) fn length(clip: &Clip) -> Option<f64> {
    let (from, to) = (clip.cut_from.or(clip.from)?, clip.cut_to.or(clip.to)?);
    Some(to - from).filter(|s| *s > 0.0)
}

#[cfg(test)]
mod tests {
    use overseer_core::Clip;

    #[test]
    fn an_old_clip_runs_for_as_long_as_it_was_cut() {
        let clip = Clip {
            from: Some(0.0),
            to: Some(4.0),
            cut_from: Some(10.0),
            cut_to: Some(20.0),
            ..Clip::default()
        };
        assert_eq!(super::length(&clip), Some(10.0));
    }
}
