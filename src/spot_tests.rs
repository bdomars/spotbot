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
