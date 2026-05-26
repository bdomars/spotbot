use crate::config::Config;
use crate::grouping::{GroupEvent, SpotGroup, SpotGrouper};
use crate::output::format_completed_groups;
use crate::spot::parse_spot;
use crate::time::current_time_ms;
use crate::ui::TerminalFeed;
use std::io;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::{self, Duration};

pub(crate) async fn process_lines(
    reader: impl AsyncBufRead + Unpin,
    config: &Config,
    log: &mut (impl AsyncWrite + Unpin),
) -> io::Result<()> {
    process_lines_with_clock(reader, config, log, current_time_ms).await
}

pub(crate) async fn process_lines_with_clock(
    reader: impl AsyncBufRead + Unpin,
    config: &Config,
    log: &mut (impl AsyncWrite + Unpin),
    mut clock: impl FnMut() -> u128,
) -> io::Result<()> {
    let mut groups = SpotGrouper::new(config.group_timeout_ms);
    let mut completed_groups = Vec::new();
    let mut lines = reader.lines();

    while let Some(line) = lines.next_line().await? {
        let now = clock();
        for group in groups.expire_before(now) {
            completed_groups.push(group);
        }

        if let Some(spot) = parse_spot(&line, now).filter(|spot| config.matches_spot(spot)) {
            for event in groups.add(spot) {
                if let GroupEvent::Expired(group) = event {
                    completed_groups.push(group);
                }
            }
        }
    }

    for group in groups.finish() {
        completed_groups.push(group);
    }

    emit_completed_groups(&completed_groups, log).await?;

    Ok(())
}

pub(crate) async fn process_live_lines(
    reader: impl AsyncBufRead + Unpin,
    config: &Config,
    log: &mut (impl AsyncWrite + Unpin),
) -> io::Result<()> {
    let mut groups = SpotGrouper::new(config.group_timeout_ms);
    let mut feed = TerminalFeed::new(config.group_timeout_ms)?;
    let mut lines = reader.lines();
    let mut flush_timer = time::interval(Duration::from_millis(250));
    feed.render(current_time_ms())?;

    let result = async {
        loop {
            tokio::select! {
                line = lines.next_line() => {
                    let Some(line) = line? else {
                        break;
                    };

                    let now = current_time_ms();
                    for group in groups.expire_before(now) {
                        feed.apply(GroupEvent::Expired(group.clone()));
                        write_group_to_log(&group, log).await?;
                    }

                    if let Some(spot) = parse_spot(&line, now).filter(|spot| config.matches_spot(spot)) {
                        for event in groups.add(spot) {
                            if let GroupEvent::Expired(group) = &event {
                                write_group_to_log(group, log).await?;
                            }
                            feed.apply(event);
                        }
                    }
                    feed.render(now)?;
                }
                _ = flush_timer.tick() => {
                    if feed.handle_input()? {
                        break;
                    }

                    let now = current_time_ms();
                    for group in groups.expire_before(now) {
                        feed.apply(GroupEvent::Expired(group.clone()));
                        write_group_to_log(&group, log).await?;
                    }
                    feed.render(now)?;
                }
            }
        }

        for group in groups.finish() {
            feed.apply(GroupEvent::Expired(group.clone()));
            write_group_to_log(&group, log).await?;
        }
        feed.render(current_time_ms())?;

        Ok(())
    }
    .await;

    feed.finish()?;
    result
}

async fn emit_completed_groups(
    groups: &[SpotGroup],
    log: &mut (impl AsyncWrite + Unpin),
) -> io::Result<()> {
    let output = format_completed_groups(groups);
    print!("{output}");
    log.write_all(output.as_bytes()).await?;
    log.flush().await
}

async fn write_group_to_log(
    group: &SpotGroup,
    log: &mut (impl AsyncWrite + Unpin),
) -> io::Result<()> {
    log.write_all(format!("{group:#?}\n").as_bytes()).await?;
    log.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{
        DEFAULT_GROUP_TIMEOUT_MS, DEFAULT_HOST, DEFAULT_LOG_PATH, FrequencyRange,
        normalize_callsign,
    };
    use tokio::io::BufReader;

    #[tokio::test]
    async fn logs_all_parsed_spots() {
        let input = "DX de SE5E-#:   14042.00  OH1DQQ         CW    16 dB  19 WPM  CQ      1513Z\n\
                     DX de TF3Y-#:   21028.00  YU1YV          CW     6 dB  28 WPM  CQ      1513Z\n";
        let mut output = Vec::new();

        process_lines_with_timestamps(
            BufReader::new(input.as_bytes()),
            test_config(),
            &mut output,
            &[0, 1],
        )
        .await
        .unwrap();

        let output = String::from_utf8(output).unwrap();
        assert!(output.contains("OH1DQQ"));
        assert!(output.contains("YU1YV"));
    }

    #[tokio::test]
    async fn filters_to_20m_cw_spots() {
        let input = "DX de A-#:   13999.90  TOOLOW         CW    16 dB  19 WPM  CQ      1513Z\n\
                     DX de B-#:   14000.00  LOWEDGE        CW    16 dB  19 WPM  CQ      1513Z\n\
                     DX de C-#:   14150.00  HIGHEDGE       CW    16 dB  19 WPM  CQ      1513Z\n\
                     DX de D-#:   14150.10  TOOHIGH        CW    16 dB  19 WPM  CQ      1513Z\n\
                     DX de E-#:   14042.00  NOTCW          FT8   16 dB  19 WPM  CQ      1513Z\n";
        let mut output = Vec::new();

        process_lines_with_timestamps(
            BufReader::new(input.as_bytes()),
            test_config().with_frequency_range(14000.0, 14150.0, &["CW"]),
            &mut output,
            &[0, 1, 2, 3, 4],
        )
        .await
        .unwrap();

        let output = String::from_utf8(output).unwrap();
        assert!(output.contains("LOWEDGE"));
        assert!(output.contains("HIGHEDGE"));
        assert!(!output.contains("TOOLOW"));
        assert!(!output.contains("TOOHIGH"));
        assert!(!output.contains("NOTCW"));
    }

    #[tokio::test]
    async fn filters_to_configured_callsigns() {
        let input = "DX de A-#:   14042.00  KEEP1          CW    16 dB  19 WPM  CQ      1513Z\n\
                     DX de B-#:   14042.10  DROP           CW    12 dB  20 WPM  CQ      1513Z\n\
                     DX de C-#:   14043.00  KEEP2          CW    10 dB  21 WPM  CQ      1513Z\n";
        let mut output = Vec::new();

        process_lines_with_timestamps(
            BufReader::new(input.as_bytes()),
            test_config().with_callsigns(&["keep1", "KEEP2"]),
            &mut output,
            &[0, 1, 2],
        )
        .await
        .unwrap();

        let output = String::from_utf8(output).unwrap();
        assert!(output.contains("KEEP1"));
        assert!(output.contains("KEEP2"));
        assert!(!output.contains("DROP"));
    }

    #[tokio::test]
    async fn combines_callsign_and_frequency_filters() {
        let input = "DX de A-#:   14042.00  KEEP           CW    16 dB  19 WPM  CQ      1513Z\n\
                     DX de B-#:   21042.10  KEEP           CW    12 dB  20 WPM  CQ      1513Z\n\
                     DX de C-#:   14043.00  OTHER          CW    10 dB  21 WPM  CQ      1513Z\n";
        let mut output = Vec::new();

        process_lines_with_timestamps(
            BufReader::new(input.as_bytes()),
            test_config()
                .with_callsigns(&["KEEP"])
                .with_frequency_range(14000.0, 14150.0, &["CW"]),
            &mut output,
            &[0, 1, 2],
        )
        .await
        .unwrap();

        let output = String::from_utf8(output).unwrap();
        assert!(output.contains("KEEP"));
        assert!(!output.contains("21042.10"));
        assert!(!output.contains("OTHER"));
    }

    #[tokio::test]
    async fn groups_same_dx_within_group_window() {
        let input = "DX de A-#:   14042.00  SAME           CW    16 dB  19 WPM  CQ      1513Z\n\
                     DX de B-#:   14042.10  SAME           CW    12 dB  20 WPM  CQ      1514Z\n\
                     DX de C-#:   14043.00  OTHER          CW    10 dB  21 WPM  CQ      1515Z\n";
        let mut output = Vec::new();

        process_lines_with_timestamps(
            BufReader::new(input.as_bytes()),
            test_config().with_frequency_range(14000.0, 14150.0, &["CW"]),
            &mut output,
            &[0, 60_000, 120_000],
        )
        .await
        .unwrap();

        let output = String::from_utf8(output).unwrap();
        assert!(output.contains("SAME  2 spots  14042.00-14042.10 kHz  complete"));
        assert!(output.contains("1513Z A-#"));
        assert!(output.contains("1514Z B-#"));
    }

    #[tokio::test]
    async fn starts_new_group_after_group_window() {
        let input = "DX de A-#:   14042.00  SAME           CW    16 dB  19 WPM  CQ      1513Z\n\
                     DX de B-#:   14042.10  SAME           CW    12 dB  20 WPM  CQ      1515Z\n";
        let mut output = Vec::new();

        process_lines_with_timestamps(
            BufReader::new(input.as_bytes()),
            test_config().with_frequency_range(14000.0, 14150.0, &["CW"]),
            &mut output,
            &[0, 300_001],
        )
        .await
        .unwrap();

        let output = String::from_utf8(output).unwrap();
        assert_eq!(output.matches("SAME  1 spots").count(), 2);
    }

    async fn process_lines_with_timestamps(
        reader: impl AsyncBufRead + Unpin,
        config: Config,
        log: &mut (impl AsyncWrite + Unpin),
        timestamps: &[u128],
    ) -> io::Result<()> {
        let mut timestamps = timestamps.iter().copied();
        process_lines_with_clock(reader, &config, log, || {
            timestamps.next().unwrap_or_default()
        })
        .await
    }

    fn test_config() -> Config {
        Config {
            login_callsign: "N0CALL".to_string(),
            host: DEFAULT_HOST.to_string(),
            port: 7000,
            log_path: DEFAULT_LOG_PATH.to_string(),
            input_path: None,
            group_timeout_ms: DEFAULT_GROUP_TIMEOUT_MS,
            callsigns: Vec::new(),
            frequency_ranges: Vec::new(),
        }
    }

    trait TestConfigExt {
        fn with_callsigns(self, callsigns: &[&str]) -> Self;
        fn with_frequency_range(self, min_khz: f64, max_khz: f64, modes: &[&str]) -> Self;
    }

    impl TestConfigExt for Config {
        fn with_callsigns(mut self, callsigns: &[&str]) -> Self {
            self.callsigns = callsigns
                .iter()
                .map(|callsign| normalize_callsign(callsign))
                .collect();
            self
        }

        fn with_frequency_range(mut self, min_khz: f64, max_khz: f64, modes: &[&str]) -> Self {
            self.frequency_ranges.push(FrequencyRange {
                min_khz,
                max_khz,
                modes: modes.iter().map(|mode| mode.to_ascii_uppercase()).collect(),
            });
            self
        }
    }
}
