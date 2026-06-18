use crate::grouping::SpotGroup;
use crate::spot::Spot;

pub(crate) const GROUP_DX_WIDTH: usize = 12;
pub(crate) const GROUP_SPOTS_WIDTH: usize = 8;
pub(crate) const GROUP_FREQUENCY_WIDTH: usize = 23;
pub(crate) const GROUP_WPM_WIDTH: usize = 11;

pub(crate) fn format_completed_groups(groups: &[SpotGroup]) -> String {
    if groups.is_empty() {
        return "Waiting for matching spots...\n".to_string();
    }

    let mut output = String::new();
    for group in groups {
        for line in format_group_text_lines(group, "complete") {
            output.push_str(&line);
            output.push('\n');
        }
        output.push('\n');
    }
    output
}

pub(crate) fn format_group_header(group: &SpotGroup, status: &str) -> String {
    format!(
        "{:<GROUP_DX_WIDTH$}  {:>GROUP_SPOTS_WIDTH$}  {:<GROUP_FREQUENCY_WIDTH$}  {:<GROUP_WPM_WIDTH$}  {}",
        group.dx,
        format!("{} spots", group.spots.len()),
        frequency_summary(group),
        wpm_summary(group),
        status,
    )
}

pub(crate) fn format_spot_row(spot: &Spot) -> String {
    format!(
        "  {} {:<10} {:>9} {:<4} {:>6} {:>7} {}",
        spot.reported_time,
        spot.spotter,
        spot.frequency,
        spot.mode,
        spot.signal,
        spot.speed,
        spot.comment
    )
}

pub(crate) fn frequency_summary(group: &SpotGroup) -> String {
    let frequencies = group
        .spots
        .iter()
        .filter_map(|spot| spot.frequency.parse::<f64>().ok())
        .collect::<Vec<_>>();

    if frequencies.is_empty() {
        return "unknown kHz".to_string();
    }

    let min = frequencies
        .iter()
        .copied()
        .fold(f64::INFINITY, |left, right| left.min(right));
    let max = frequencies
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, |left, right| left.max(right));

    if (max - min).abs() < f64::EPSILON {
        format!("{min:.2} kHz")
    } else {
        format!("{min:.2}-{max:.2} kHz")
    }
}

pub(crate) fn wpm_summary(group: &SpotGroup) -> String {
    group
        .spots
        .iter()
        .filter_map(|spot| parse_wpm(&spot.speed))
        .max()
        .map(|wpm| format!("{wpm} WPM"))
        .unwrap_or_else(|| "unknown WPM".to_string())
}

fn parse_wpm(speed: &str) -> Option<u16> {
    let mut parts = speed.split_whitespace();
    let wpm = parts.next()?.parse::<u16>().ok()?;
    parts
        .next()
        .is_some_and(|unit| unit.eq_ignore_ascii_case("WPM"))
        .then_some(wpm)
}

fn format_group_text_lines(group: &SpotGroup, status: &str) -> Vec<String> {
    let mut lines = vec![format_group_header(group, status)];

    for spot in &group.spots {
        lines.push(format_spot_row(spot));
    }

    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(speed: &str) -> Spot {
        Spot {
            received_at_ms: 0,
            spotter: "A-#".to_string(),
            frequency: "14042.00".to_string(),
            dx: "SAME".to_string(),
            mode: "CW".to_string(),
            signal: "16 dB".to_string(),
            speed: speed.to_string(),
            comment: "CQ".to_string(),
            reported_time: "1513Z".to_string(),
        }
    }

    fn group(spots: Vec<Spot>) -> SpotGroup {
        SpotGroup {
            id: 1,
            dx: "SAME".to_string(),
            first_received_at_ms: 0,
            last_received_at_ms: 0,
            spots,
        }
    }

    #[test]
    fn summarizes_highest_reported_wpm() {
        let group = group(vec![spot("19 WPM"), spot("28 WPM"), spot("21 WPM")]);

        assert_eq!(wpm_summary(&group), "28 WPM");
    }

    #[test]
    fn summarizes_unknown_wpm_when_speeds_do_not_parse() {
        let group = group(vec![spot("FAST"), spot("19 CPM")]);

        assert_eq!(wpm_summary(&group), "unknown WPM");
    }

    #[test]
    fn formats_group_header_with_aligned_columns() {
        let group = group(vec![spot("19 WPM"), spot("28 WPM")]);

        assert_eq!(
            format_group_header(&group, "complete"),
            "SAME          2 spots  14042.00 kHz             28 WPM       complete"
        );
    }
}
