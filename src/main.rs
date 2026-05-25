use std::collections::BTreeMap;
use std::env;
use std::io;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::fs::{File, OpenOptions};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::time::{self, Duration};

const DEFAULT_HOST: &str = "telnet.reversebeacon.net";
const DEFAULT_PORT: u16 = 7000;
const DEFAULT_LOG_PATH: &str = "spots.log";

#[derive(Debug)]
struct Config {
    callsign: String,
    host: String,
    port: u16,
    log_path: String,
    input_path: Option<String>,
    filter: Option<Filter>,
}

#[derive(Debug, Clone, Copy)]
enum Filter {
    Cw20m,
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
    dx: String,
    first_received_at_ms: u128,
    last_received_at_ms: u128,
    spots: Vec<Spot>,
}

#[tokio::main]
async fn main() -> io::Result<()> {
    let config = match Config::from_args(env::args().skip(1)) {
        Ok(config) => config,
        Err(message) => {
            eprintln!("{message}");
            eprintln!();
            eprintln!("{}", usage());
            std::process::exit(2);
        }
    };

    let mut log = open_log(&config.log_path).await?;

    if let Some(input_path) = &config.input_path {
        let file = File::open(input_path).await?;
        let reader = BufReader::new(file);
        process_lines(reader, &config.callsign, config.filter, &mut log).await
    } else {
        run_telnet(&config, &mut log).await
    }
}

impl Config {
    fn from_args(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut callsign = None;
        let mut host = DEFAULT_HOST.to_string();
        let mut port = DEFAULT_PORT;
        let mut log_path = DEFAULT_LOG_PATH.to_string();
        let mut input_path = None;
        let mut filter = None;

        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--call" | "-c" => callsign = Some(next_value(&mut args, &arg)?),
                "--host" => host = next_value(&mut args, &arg)?,
                "--port" | "-p" => {
                    let value = next_value(&mut args, &arg)?;
                    port = value
                        .parse()
                        .map_err(|_| format!("invalid port: {value}"))?;
                }
                "--log" | "-l" => log_path = next_value(&mut args, &arg)?,
                "--input" | "-i" => input_path = Some(next_value(&mut args, &arg)?),
                "--20m-cw" => filter = Some(Filter::Cw20m),
                "--help" | "-h" => return Err(usage().to_string()),
                other => return Err(format!("unknown argument: {other}")),
            }
        }

        let callsign = callsign.ok_or_else(|| "missing required --call CALLSIGN".to_string())?;

        Ok(Self {
            callsign: normalize_callsign(&callsign),
            host,
            port,
            log_path,
            input_path,
            filter,
        })
    }
}

fn next_value(args: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, String> {
    args.next()
        .ok_or_else(|| format!("{flag} requires a value"))
}

fn usage() -> &'static str {
    "Usage: spotbot --call CALLSIGN [--host HOST] [--port PORT] [--log PATH] [--input PATH] [--20m-cw]\n\
     \n\
     Examples:\n\
       spotbot --call OH1DQQ\n\
       spotbot --call OH1DQQ --input sample.telnet.log --log spots.log\n\
       spotbot --call OH1DQQ --20m-cw"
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
    stream.write_all(config.callsign.as_bytes()).await?;
    stream.write_all(b"\n").await?;
    stream.flush().await?;

    let reader = BufReader::new(stream);
    process_live_lines(reader, &config.callsign, config.filter, log).await
}

async fn process_lines(
    reader: impl AsyncBufRead + Unpin,
    _callsign: &str,
    filter: Option<Filter>,
    log: &mut (impl AsyncWrite + Unpin),
) -> io::Result<()> {
    process_lines_with_clock(reader, _callsign, filter, log, current_time_ms).await
}

async fn process_lines_with_clock(
    reader: impl AsyncBufRead + Unpin,
    _callsign: &str,
    filter: Option<Filter>,
    log: &mut (impl AsyncWrite + Unpin),
    mut clock: impl FnMut() -> u128,
) -> io::Result<()> {
    let mut groups = SpotGrouper::new();
    let mut lines = reader.lines();

    while let Some(line) = lines.next_line().await? {
        let now = clock();
        for group in groups.expire_before(now) {
            emit_group(&group, log).await?;
        }

        if let Some(spot) = spot_from_line(&line, filter, now) {
            for group in groups.add(spot) {
                emit_group(&group, log).await?;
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
    _callsign: &str,
    filter: Option<Filter>,
    log: &mut (impl AsyncWrite + Unpin),
) -> io::Result<()> {
    let mut groups = SpotGrouper::new();
    let mut lines = reader.lines();
    let mut flush_timer = time::interval(Duration::from_secs(1));

    loop {
        tokio::select! {
            line = lines.next_line() => {
                let Some(line) = line? else {
                    break;
                };

                let now = current_time_ms();
                for group in groups.expire_before(now) {
                    emit_group(&group, log).await?;
                }

                if let Some(spot) = spot_from_line(&line, filter, now) {
                    for group in groups.add(spot) {
                        emit_group(&group, log).await?;
                    }
                }
            }
            _ = flush_timer.tick() => {
                for group in groups.expire_before(current_time_ms()) {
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

fn spot_from_line(line: &str, filter: Option<Filter>, received_at_ms: u128) -> Option<Spot> {
    if !line.starts_with("DX de ") {
        return None;
    }

    let spot = parse_spot(line, received_at_ms)?;
    matches_filter(&spot, filter).then_some(spot)
}

async fn emit_group(group: &SpotGroup, log: &mut (impl AsyncWrite + Unpin)) -> io::Result<()> {
    println!("{group:#?}");
    log.write_all(format!("{group:#?}\n").as_bytes()).await?;
    log.flush().await
}

fn matches_filter(spot: &Spot, filter: Option<Filter>) -> bool {
    match filter {
        Some(Filter::Cw20m) => spot.is_20m_cw(),
        None => true,
    }
}

struct SpotGrouper {
    groups: BTreeMap<String, SpotGroup>,
}

impl SpotGrouper {
    fn new() -> Self {
        Self {
            groups: BTreeMap::new(),
        }
    }

    fn add(&mut self, spot: Spot) -> Vec<SpotGroup> {
        let expired = self.expire_before(spot.received_at_ms);
        let dx = spot.dx.clone();

        if let Some(group) = self.groups.get_mut(&dx) {
            group.last_received_at_ms = spot.received_at_ms;
            group.spots.push(spot);
        } else {
            self.groups.insert(dx.clone(), SpotGroup::new(dx, spot));
        }

        expired
    }

    fn expire_before(&mut self, received_at_ms: u128) -> Vec<SpotGroup> {
        let expired_callsigns = self
            .groups
            .iter()
            .filter_map(|(dx, group)| {
                let elapsed_ms = received_at_ms.saturating_sub(group.first_received_at_ms);
                (elapsed_ms > 60_000).then(|| dx.clone())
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
    fn new(dx: String, spot: Spot) -> Self {
        Self {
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
    let mode = fields.next()?.to_string();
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

impl Spot {
    fn is_20m_cw(&self) -> bool {
        self.mode == "CW"
            && self
                .frequency
                .parse::<f64>()
                .is_ok_and(|frequency| (14000.0..=14150.0).contains(&frequency))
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
            "OH1DQQ",
            None,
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
            "OH1DQQ",
            Some(Filter::Cw20m),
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
    async fn groups_same_dx_within_one_minute() {
        let input = "DX de A-#:   14042.00  SAME           CW    16 dB  19 WPM  CQ      1513Z\n\
                     DX de B-#:   14042.10  SAME           CW    12 dB  20 WPM  CQ      1514Z\n\
                     DX de C-#:   14043.00  OTHER          CW    10 dB  21 WPM  CQ      1515Z\n";
        let mut output = Vec::new();

        process_lines_with_timestamps(
            BufReader::new(input.as_bytes()),
            "OH1DQQ",
            Some(Filter::Cw20m),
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
    async fn starts_new_group_after_one_minute_window() {
        let input = "DX de A-#:   14042.00  SAME           CW    16 dB  19 WPM  CQ      1513Z\n\
                     DX de B-#:   14042.10  SAME           CW    12 dB  20 WPM  CQ      1515Z\n";
        let mut output = Vec::new();

        process_lines_with_timestamps(
            BufReader::new(input.as_bytes()),
            "OH1DQQ",
            Some(Filter::Cw20m),
            &mut output,
            &[0, 60_001],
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
        let mut groups = SpotGrouper::new();

        assert!(groups.add(spot).is_empty());
        assert!(groups.expire_before(60_000).is_empty());

        let expired = groups.expire_before(60_001);
        assert_eq!(expired.len(), 1);
        assert_eq!(expired[0].dx, "SAME");
    }

    async fn process_lines_with_timestamps(
        reader: impl AsyncBufRead + Unpin,
        callsign: &str,
        filter: Option<Filter>,
        log: &mut (impl AsyncWrite + Unpin),
        timestamps: &[u128],
    ) -> io::Result<()> {
        let mut timestamps = timestamps.iter().copied();
        process_lines_with_clock(reader, callsign, filter, log, || {
            timestamps.next().unwrap_or_default()
        })
        .await
    }
}
