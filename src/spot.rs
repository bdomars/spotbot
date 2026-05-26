#[derive(Debug, PartialEq, Clone)]
pub(crate) struct Spot {
    pub(crate) received_at_ms: u128,
    pub(crate) spotter: String,
    pub(crate) frequency: String,
    pub(crate) dx: String,
    pub(crate) mode: String,
    pub(crate) signal: String,
    pub(crate) speed: String,
    pub(crate) comment: String,
    pub(crate) reported_time: String,
}

pub(crate) fn parse_spot(line: &str, received_at_ms: u128) -> Option<Spot> {
    let line = line.strip_prefix("DX de ")?;
    let mut fields = line.split_whitespace();

    let spotter = fields.next()?.trim_end_matches(':').to_string();
    let frequency = fields.next()?.to_string();
    let dx = fields.next()?.to_string();
    let mode = fields.next()?.to_ascii_uppercase();
    let signal = format!("{} {}", fields.next()?, fields.next()?);
    let speed = format!("{} {}", fields.next()?, fields.next()?);
    let reported_time = fields.next_back()?.to_string();
    let comment = fields.collect::<Vec<_>>().join(" ");

    Some(Spot {
        received_at_ms,
        spotter,
        frequency,
        dx,
        mode,
        signal,
        speed,
        comment,
        reported_time,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_reverse_beacon_spot() {
        let spot = parse_spot(
            "DX de SE5E-#:   14042.00  M0KNG          CW    16 dB  19 WPM  CQ      1513Z",
            1_771_764_780_000,
        )
        .expect("spot should parse");

        assert_eq!(
            spot,
            Spot {
                received_at_ms: 1_771_764_780_000,
                spotter: "SE5E-#".to_string(),
                frequency: "14042.00".to_string(),
                dx: "M0KNG".to_string(),
                mode: "CW".to_string(),
                signal: "16 dB".to_string(),
                speed: "19 WPM".to_string(),
                comment: "CQ".to_string(),
                reported_time: "1513Z".to_string(),
            }
        );
    }

    #[test]
    fn ignores_non_spot_lines() {
        assert_eq!(parse_spot("Hello, OH1DQQ! Connected.", 0), None);
    }
}
