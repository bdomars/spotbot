use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{
    Terminal,
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph},
};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::env;
use std::io::{self, Stdout};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::fs::{File, OpenOptions};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::time::{self, Duration};

const DEFAULT_HOST: &str = "telnet.reversebeacon.net";
const DEFAULT_PORT: u16 = 7000;
const DEFAULT_LOG_PATH: &str = "spots.log";
const DEFAULT_CONFIG_PATH: &str = "config.toml";
const DEFAULT_GROUP_TIMEOUT_MS: u128 = 300_000;

#[derive(Debug)]
struct Config {
    login_callsign: String,
    host: String,
    port: u16,
    log_path: String,
    input_path: Option<String>,
    group_timeout_ms: u128,
    callsigns: Vec<String>,
    frequency_ranges: Vec<FrequencyRange>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct FrequencyRange {
    min_khz: f64,
    max_khz: f64,
    #[serde(default)]
    modes: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
struct ConfigFile {
    login_callsign: Option<String>,
    host: Option<String>,
    port: Option<u16>,
    log_path: Option<String>,
    input_path: Option<String>,
    group_timeout_secs: Option<u64>,
    callsigns: Option<Vec<String>>,
    frequency_ranges: Option<Vec<FrequencyRange>>,
}

#[derive(Debug)]
struct CliArgs {
    config_path: String,
    input_path: Option<String>,
}

#[derive(Debug, PartialEq, Clone)]
struct Spot {
    received_at_ms: u128,
    spotter: String,
    frequency: String,
    dx: String,
    mode: String,
    signal: String,
    speed: String,
    comment: String,
    reported_time: String,
}

#[derive(Debug, PartialEq, Clone)]
struct SpotGroup {
    id: u64,
    dx: String,
    first_received_at_ms: u128,
    last_received_at_ms: u128,
    spots: Vec<Spot>,
}

#[derive(Debug, PartialEq, Clone)]
enum GroupEvent {
    Created(SpotGroup),
    Updated(SpotGroup),
    Expired(SpotGroup),
}

#[tokio::main]
async fn main() -> io::Result<()> {
    let cli_args = match CliArgs::from_args(env::args().skip(1)) {
        Ok(cli_args) => cli_args,
        Err(message) => {
            eprintln!("{message}");
            eprintln!();
            eprintln!("{}", usage());
            std::process::exit(2);
        }
    };

    let config = match Config::load(&cli_args).await {
        Ok(config) => config,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2);
        }
    };

    let mut log = open_log(&config.log_path).await?;

    if let Some(input_path) = &config.input_path {
        let file = File::open(input_path).await?;
        let reader = BufReader::new(file);
        process_lines(reader, &config, &mut log).await
    } else {
        run_telnet(&config, &mut log).await
    }
}

impl CliArgs {
    fn from_args(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut config_path = DEFAULT_CONFIG_PATH.to_string();
        let mut input_path = None;

        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--config" => config_path = next_value(&mut args, &arg)?,
                "--input" | "-i" => input_path = Some(next_value(&mut args, &arg)?),
                "--help" | "-h" => return Err(usage().to_string()),
                other => return Err(format!("unknown argument: {other}")),
            }
        }

        Ok(Self {
            config_path,
            input_path,
        })
    }
}

impl Config {
    async fn load(cli_args: &CliArgs) -> Result<Self, String> {
        let config_file = match tokio::fs::read_to_string(&cli_args.config_path).await {
            Ok(contents) => toml::from_str::<ConfigFile>(&contents)
                .map_err(|err| format!("failed to parse {}: {err}", cli_args.config_path))?,
            Err(err) if err.kind() == io::ErrorKind::NotFound => ConfigFile::default(),
            Err(err) => return Err(format!("failed to read {}: {err}", cli_args.config_path)),
        };

        let callsigns = config_file
            .callsigns
            .unwrap_or_default()
            .into_iter()
            .map(|callsign| normalize_callsign(&callsign))
            .filter(|callsign| !callsign.is_empty())
            .collect();

        let frequency_ranges = config_file
            .frequency_ranges
            .unwrap_or_default()
            .into_iter()
            .map(FrequencyRange::normalized)
            .collect::<Result<Vec<_>, _>>()?;

        Ok(Self {
            login_callsign: config_file
                .login_callsign
                .map(|callsign| normalize_callsign(&callsign))
                .unwrap_or_else(|| "N0CALL".to_string()),
            host: config_file.host.unwrap_or_else(|| DEFAULT_HOST.to_string()),
            port: config_file.port.unwrap_or(DEFAULT_PORT),
            log_path: config_file
                .log_path
                .unwrap_or_else(|| DEFAULT_LOG_PATH.to_string()),
            input_path: cli_args.input_path.clone().or(config_file.input_path),
            group_timeout_ms: config_file
                .group_timeout_secs
                .map(|seconds| u128::from(seconds) * 1000)
                .unwrap_or(DEFAULT_GROUP_TIMEOUT_MS),
            callsigns,
            frequency_ranges,
        })
    }
}

impl FrequencyRange {
    fn normalized(mut self) -> Result<Self, String> {
        if self.min_khz > self.max_khz {
            return Err(format!(
                "frequency range min_khz {} is greater than max_khz {}",
                self.min_khz, self.max_khz
            ));
        }

        self.modes = self
            .modes
            .into_iter()
            .map(|mode| mode.trim().to_ascii_uppercase())
            .filter(|mode| !mode.is_empty())
            .collect();

        Ok(self)
    }

    fn matches(&self, spot: &Spot) -> bool {
        let Ok(frequency) = spot.frequency.parse::<f64>() else {
            return false;
        };

        (self.min_khz..=self.max_khz).contains(&frequency)
            && (self.modes.is_empty() || self.modes.iter().any(|mode| mode == &spot.mode))
    }
}

fn next_value(args: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, String> {
    args.next()
        .ok_or_else(|| format!("{flag} requires a value"))
}

fn usage() -> &'static str {
    "Usage: spotbot [--config PATH] [--input PATH]\n\
     \n\
     Examples:\n\
       spotbot\n\
       spotbot --config config.toml\n\
       spotbot --input sample.telnet.log"
}

async fn open_log(path: &str) -> io::Result<File> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .await
}

async fn run_telnet(config: &Config, log: &mut (impl AsyncWrite + Unpin)) -> io::Result<()> {
    let address = format!("{}:{}", config.host, config.port);
    eprintln!("connecting to {address}...");

    let mut stream = TcpStream::connect(&address).await?;
    stream.write_all(config.login_callsign.as_bytes()).await?;
    stream.write_all(b"\n").await?;
    stream.flush().await?;

    let reader = BufReader::new(stream);
    process_live_lines(reader, config, log).await
}

async fn process_lines(
    reader: impl AsyncBufRead + Unpin,
    config: &Config,
    log: &mut (impl AsyncWrite + Unpin),
) -> io::Result<()> {
    process_lines_with_clock(reader, config, log, current_time_ms).await
}

async fn process_lines_with_clock(
    reader: impl AsyncBufRead + Unpin,
    config: &Config,
    log: &mut (impl AsyncWrite + Unpin),
    mut clock: impl FnMut() -> u128,
) -> io::Result<()> {
    let mut groups = SpotGrouper::new(config.group_timeout_ms);
    let mut lines = reader.lines();

    while let Some(line) = lines.next_line().await? {
        let now = clock();
        for group in groups.expire_before(now) {
            emit_group(&group, log).await?;
        }

        if let Some(spot) = spot_from_line(&line, config, now) {
            for event in groups.add(spot) {
                if let GroupEvent::Expired(group) = event {
                    emit_group(&group, log).await?;
                }
            }
        }
    }

    for group in groups.finish() {
        emit_group(&group, log).await?;
    }

    Ok(())
}

async fn process_live_lines(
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

                    if let Some(spot) = spot_from_line(&line, config, now) {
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

fn spot_from_line(line: &str, config: &Config, received_at_ms: u128) -> Option<Spot> {
    if !line.starts_with("DX de ") {
        return None;
    }

    let spot = parse_spot(line, received_at_ms)?;
    config.matches_spot(&spot).then_some(spot)
}

async fn emit_group(group: &SpotGroup, log: &mut (impl AsyncWrite + Unpin)) -> io::Result<()> {
    println!("{group:#?}");
    write_group_to_log(group, log).await
}

async fn write_group_to_log(
    group: &SpotGroup,
    log: &mut (impl AsyncWrite + Unpin),
) -> io::Result<()> {
    log.write_all(format!("{group:#?}\n").as_bytes()).await?;
    log.flush().await
}

#[derive(Debug, Clone)]
struct FeedGroup {
    group: SpotGroup,
    expired: bool,
}

struct TerminalFeed {
    groups: Vec<FeedGroup>,
    timeout_ms: u128,
    terminal: Terminal<CrosstermBackend<Stdout>>,
    scroll_from_bottom: u16,
    follow_bottom: bool,
    restored: bool,
}

impl TerminalFeed {
    fn new(timeout_ms: u128) -> io::Result<Self> {
        let mut stdout = io::stdout();
        enable_raw_mode()?;
        execute!(stdout, EnterAlternateScreen)?;
        let mut terminal = Terminal::new(CrosstermBackend::new(stdout))?;
        terminal.hide_cursor()?;
        terminal.clear()?;

        Ok(Self {
            groups: Vec::new(),
            timeout_ms,
            terminal,
            scroll_from_bottom: 0,
            follow_bottom: true,
            restored: false,
        })
    }

    fn apply(&mut self, event: GroupEvent) {
        match event {
            GroupEvent::Created(group) => self.groups.push(FeedGroup {
                group,
                expired: false,
            }),
            GroupEvent::Updated(group) => {
                if let Some(feed_group) = self
                    .groups
                    .iter_mut()
                    .find(|item| item.group.id == group.id)
                {
                    feed_group.group = group;
                }
            }
            GroupEvent::Expired(group) => {
                if let Some(feed_group) = self
                    .groups
                    .iter_mut()
                    .find(|item| item.group.id == group.id)
                {
                    feed_group.group = group;
                    feed_group.expired = true;
                } else {
                    self.groups.push(FeedGroup {
                        group,
                        expired: true,
                    });
                }
            }
        }

        if self.follow_bottom {
            self.scroll_from_bottom = 0;
        }
    }

    fn handle_input(&mut self) -> io::Result<bool> {
        while event::poll(Duration::from_millis(0))? {
            let Event::Key(key) = event::read()? else {
                continue;
            };

            if key.kind != KeyEventKind::Press {
                continue;
            }

            match key.code {
                KeyCode::Char('q') | KeyCode::Esc => return Ok(true),
                KeyCode::End => {
                    self.follow_bottom = true;
                    self.scroll_from_bottom = 0;
                }
                KeyCode::Up => {
                    self.follow_bottom = false;
                    self.scroll_from_bottom = self.scroll_from_bottom.saturating_add(1);
                }
                KeyCode::PageUp => {
                    self.follow_bottom = false;
                    self.scroll_from_bottom = self.scroll_from_bottom.saturating_add(10);
                }
                KeyCode::Down => {
                    self.scroll_from_bottom = self.scroll_from_bottom.saturating_sub(1);
                    self.follow_bottom = self.scroll_from_bottom == 0;
                }
                KeyCode::PageDown => {
                    self.scroll_from_bottom = self.scroll_from_bottom.saturating_sub(10);
                    self.follow_bottom = self.scroll_from_bottom == 0;
                }
                _ => {}
            }
        }

        Ok(false)
    }

    fn render(&mut self, now_ms: u128) -> io::Result<()> {
        let active_count = self.groups.iter().filter(|group| !group.expired).count();
        let total_count = self.groups.len();
        let timeout_secs = self.timeout_ms / 1000;
        let mut feed_lines = Vec::new();

        for feed_group in &self.groups {
            feed_lines.extend(feed_group.render_lines(now_ms, self.timeout_ms));
            feed_lines.push(Line::raw(""));
        }

        let scroll_from_bottom = self.scroll_from_bottom;
        let follow_bottom = self.follow_bottom;

        self.terminal.draw(|frame| {
            let area = frame.area();
            let layout = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(1), Constraint::Min(1)])
                .split(area);

            let visible_feed_lines = layout[1].height.saturating_sub(1);
            let max_scroll = feed_lines
                .len()
                .saturating_sub(visible_feed_lines as usize) as u16;
            let scroll = if follow_bottom {
                max_scroll
            } else {
                max_scroll.saturating_sub(scroll_from_bottom.min(max_scroll))
            };
            let mode = if follow_bottom { "follow" } else { "scroll" };

            let header = Line::from(vec![
                Span::styled("Spotbot", Style::default().add_modifier(Modifier::BOLD)),
                Span::raw(format!(
                    " live feed | {active_count} active | {total_count} total | {timeout_secs}s groups | {mode} | q quit"
                )),
            ]);
            frame.render_widget(Paragraph::new(header), layout[0]);

            let feed = if feed_lines.is_empty() {
                Paragraph::new(Line::styled(
                    "Waiting for matching spots...",
                    Style::default().fg(Color::DarkGray),
                ))
            } else {
                Paragraph::new(feed_lines)
            }
            .block(Block::default().borders(Borders::TOP))
            .scroll((scroll, 0));
            frame.render_widget(feed, layout[1]);
        })?;

        Ok(())
    }

    fn finish(&mut self) -> io::Result<()> {
        if self.restored {
            return Ok(());
        }

        disable_raw_mode()?;
        self.terminal.show_cursor()?;
        execute!(self.terminal.backend_mut(), LeaveAlternateScreen)?;
        self.restored = true;
        Ok(())
    }
}

impl Drop for TerminalFeed {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

impl FeedGroup {
    fn render_lines(&self, now_ms: u128, timeout_ms: u128) -> Vec<Line<'static>> {
        let status = if self.expired {
            "complete".to_string()
        } else {
            let elapsed_ms = now_ms.saturating_sub(self.group.first_received_at_ms);
            let remaining_secs = timeout_ms.saturating_sub(elapsed_ms) / 1000;
            format!("{:02}:{:02} left", remaining_secs / 60, remaining_secs % 60)
        };
        let status_color = if self.expired {
            Color::DarkGray
        } else {
            Color::Green
        };

        let mut lines = vec![Line::from(vec![
            Span::styled(
                self.group.dx.clone(),
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(format!(
                "  {} spots  {}  ",
                self.group.spots.len(),
                frequency_summary(&self.group)
            )),
            Span::styled(status, Style::default().fg(status_color)),
        ])];

        for spot in &self.group.spots {
            lines.push(Line::raw(format!(
                "  {} {:<10} {:>9} {:<4} {:>6} {:>7} {}",
                spot.reported_time,
                spot.spotter,
                spot.frequency,
                spot.mode,
                spot.signal,
                spot.speed,
                spot.comment
            )));
        }

        lines
    }
}

fn frequency_summary(group: &SpotGroup) -> String {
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

struct SpotGrouper {
    groups: BTreeMap<String, SpotGroup>,
    timeout_ms: u128,
    next_group_id: u64,
}

impl SpotGrouper {
    fn new(timeout_ms: u128) -> Self {
        Self {
            groups: BTreeMap::new(),
            timeout_ms,
            next_group_id: 1,
        }
    }

    fn add(&mut self, spot: Spot) -> Vec<GroupEvent> {
        let mut events = self
            .expire_before(spot.received_at_ms)
            .into_iter()
            .map(GroupEvent::Expired)
            .collect::<Vec<_>>();
        let dx = spot.dx.clone();

        if let Some(group) = self.groups.get_mut(&dx) {
            group.last_received_at_ms = spot.received_at_ms;
            group.spots.push(spot);
            events.push(GroupEvent::Updated(group.clone()));
        } else {
            let group = SpotGroup::new(self.next_group_id, dx.clone(), spot);
            self.next_group_id += 1;
            self.groups.insert(dx, group.clone());
            events.push(GroupEvent::Created(group));
        }

        events
    }

    fn expire_before(&mut self, received_at_ms: u128) -> Vec<SpotGroup> {
        let expired_callsigns = self
            .groups
            .iter()
            .filter_map(|(dx, group)| {
                let elapsed_ms = received_at_ms.saturating_sub(group.first_received_at_ms);
                (elapsed_ms > self.timeout_ms).then(|| dx.clone())
            })
            .collect::<Vec<_>>();

        expired_callsigns
            .into_iter()
            .filter_map(|dx| self.groups.remove(&dx))
            .collect()
    }

    fn finish(self) -> Vec<SpotGroup> {
        self.groups.into_values().collect()
    }
}

impl SpotGroup {
    fn new(id: u64, dx: String, spot: Spot) -> Self {
        Self {
            id,
            dx,
            first_received_at_ms: spot.received_at_ms,
            last_received_at_ms: spot.received_at_ms,
            spots: vec![spot],
        }
    }
}

fn parse_spot(line: &str, received_at_ms: u128) -> Option<Spot> {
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

impl Config {
    fn matches_spot(&self, spot: &Spot) -> bool {
        let callsign_matches =
            self.callsigns.is_empty() || self.callsigns.iter().any(|callsign| callsign == &spot.dx);

        let frequency_matches = self.frequency_ranges.is_empty()
            || self
                .frequency_ranges
                .iter()
                .any(|range| range.matches(spot));

        callsign_matches && frequency_matches
    }
}

fn current_time_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

fn normalize_callsign(value: &str) -> String {
    value
        .trim()
        .trim_matches(|ch: char| !ch.is_ascii_alphanumeric() && ch != '/')
        .to_ascii_uppercase()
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

    #[test]
    fn parses_toml_config() {
        let parsed = toml::from_str::<ConfigFile>(
            r#"
login_callsign = "oh1dqq"
log_path = "rbn.log"
callsigns = ["oh1dqq", "k1abc"]

[[frequency_ranges]]
min_khz = 14000.0
max_khz = 14150.0
modes = ["cw"]
"#,
        )
        .unwrap();

        assert_eq!(parsed.login_callsign.as_deref(), Some("oh1dqq"));
        assert_eq!(parsed.log_path.as_deref(), Some("rbn.log"));
        assert_eq!(parsed.callsigns.unwrap().len(), 2);
        assert_eq!(parsed.frequency_ranges.unwrap()[0].modes, vec!["cw"]);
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
        assert!(output.contains("dx: \"SAME\""));
        assert!(output.contains("first_received_at_ms: 0"));
        assert!(output.contains("last_received_at_ms: 60000"));
        assert!(output.contains("reported_time: \"1513Z\""));
        assert!(output.contains("reported_time: \"1514Z\""));
        assert!(output.contains("spotter: \"A-#\""));
        assert!(output.contains("spotter: \"B-#\""));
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
        assert_eq!(output.matches("SpotGroup").count(), 2);
    }

    #[test]
    fn expires_group_without_new_spot() {
        let spot = parse_spot(
            "DX de A-#:   14042.00  SAME           CW    16 dB  19 WPM  CQ      1513Z",
            0,
        )
        .unwrap();
        let mut groups = SpotGrouper::new(DEFAULT_GROUP_TIMEOUT_MS);

        assert!(matches!(
            groups.add(spot).as_slice(),
            [GroupEvent::Created(_)]
        ));
        assert!(groups.expire_before(300_000).is_empty());

        let expired = groups.expire_before(300_001);
        assert_eq!(expired.len(), 1);
        assert_eq!(expired[0].dx, "SAME");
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
            port: DEFAULT_PORT,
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
