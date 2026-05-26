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
    output: &mut (impl AsyncWrite + Unpin),
) -> io::Result<()> {
    process_lines_with_clock(reader, config, output, current_time_ms).await
}

pub(crate) async fn process_lines_with_clock(
    reader: impl AsyncBufRead + Unpin,
    config: &Config,
    output: &mut (impl AsyncWrite + Unpin),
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

    emit_completed_groups(&completed_groups, output).await?;

    Ok(())
}

pub(crate) async fn process_live_lines(
    reader: impl AsyncBufRead + Unpin,
    config: &Config,
    output: &mut (impl AsyncWrite + Unpin),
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
                        write_group_to_output(&group, output).await?;
                    }

                    if let Some(spot) = parse_spot(&line, now).filter(|spot| config.matches_spot(spot)) {
                        for event in groups.add(spot) {
                            if let GroupEvent::Expired(group) = &event {
                                write_group_to_output(group, output).await?;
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
                        write_group_to_output(&group, output).await?;
                    }
                    feed.render(now)?;
                }
            }
        }

        for group in groups.finish() {
            feed.apply(GroupEvent::Expired(group.clone()));
            write_group_to_output(&group, output).await?;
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
    output: &mut (impl AsyncWrite + Unpin),
) -> io::Result<()> {
    let formatted = format_completed_groups(groups);
    print!("{formatted}");
    output.write_all(formatted.as_bytes()).await?;
    output.flush().await
}

async fn write_group_to_output(
    group: &SpotGroup,
    output: &mut (impl AsyncWrite + Unpin),
) -> io::Result<()> {
    output
        .write_all(format_completed_groups(std::slice::from_ref(group)).as_bytes())
        .await?;
    output.flush().await
}

#[cfg(test)]
#[path = "app_tests.rs"]
mod app_tests;
