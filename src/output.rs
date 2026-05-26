use crate::grouping::SpotGroup;
use crate::spot::Spot;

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
        "{}  {} spots  {}  {}",
        group.dx,
        group.spots.len(),
        frequency_summary(group),
        status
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

fn format_group_text_lines(group: &SpotGroup, status: &str) -> Vec<String> {
    let mut lines = vec![format_group_header(group, status)];

    for spot in &group.spots {
        lines.push(format_spot_row(spot));
    }

    lines
}
