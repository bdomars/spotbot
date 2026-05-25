use std::env;
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::net::TcpStream;
use std::time::Duration;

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
}

#[derive(Debug, PartialEq, Eq)]
struct Spot {
    spotter: String,
    frequency: String,
    dx: String,
    mode: String,
    signal: String,
    speed: String,
    comment: String,
    time: String,
}

fn main() -> io::Result<()> {
    let config = match Config::from_args(env::args().skip(1)) {
        Ok(config) => config,
        Err(message) => {
            eprintln!("{message}");
            eprintln!();
            eprintln!("{}", usage());
            std::process::exit(2);
        }
    };

    let mut log = open_log(&config.log_path)?;

    if let Some(input_path) = &config.input_path {
        let file = File::open(input_path)?;
        let reader = BufReader::new(file);
        process_lines(reader, &config.callsign, &mut log)
    } else {
        run_telnet(&config, &mut log)
    }
}

impl Config {
    fn from_args(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut callsign = None;
        let mut host = DEFAULT_HOST.to_string();
        let mut port = DEFAULT_PORT;
        let mut log_path = DEFAULT_LOG_PATH.to_string();
        let mut input_path = None;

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
        })
    }
}

fn next_value(args: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, String> {
    args.next()
        .ok_or_else(|| format!("{flag} requires a value"))
}

fn usage() -> &'static str {
    "Usage: spotbot --call CALLSIGN [--host HOST] [--port PORT] [--log PATH] [--input PATH]\n\
     \n\
     Examples:\n\
       spotbot --call OH1DQQ\n\
       spotbot --call OH1DQQ --input sample.telnet.log --log spots.log"
}

fn open_log(path: &str) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

fn run_telnet(config: &Config, log: &mut impl Write) -> io::Result<()> {
    let address = format!("{}:{}", config.host, config.port);
    eprintln!("connecting to {address}...");

    let mut stream = TcpStream::connect(&address)?;
    stream.set_read_timeout(Some(Duration::from_secs(300)))?;
    writeln!(stream, "{}", config.callsign)?;
    stream.flush()?;

    let reader = BufReader::new(stream);
    process_lines(reader, &config.callsign, log)
}

fn process_lines(reader: impl BufRead, callsign: &str, log: &mut impl Write) -> io::Result<()> {
    for line in reader.lines() {
        let line = line?;
        let Some(spot) = parse_spot(&line) else {
            continue;
        };

        if matches_callsign(&spot.dx, callsign) || contains_callsign(&spot.comment, callsign) {
            println!("{line}");
            writeln!(log, "{line}")?;
            log.flush()?;
        }
    }

    Ok(())
}

fn parse_spot(line: &str) -> Option<Spot> {
    let line = line.strip_prefix("DX de ")?;
    let mut fields = line.split_whitespace();

    let spotter = fields.next()?.trim_end_matches(':').to_string();
    let frequency = fields.next()?.to_string();
    let dx = fields.next()?.to_string();
    let mode = fields.next()?.to_string();
    let signal = format!("{} {}", fields.next()?, fields.next()?);
    let speed = format!("{} {}", fields.next()?, fields.next()?);
    let time = fields.next_back()?.to_string();
    let comment = fields.collect::<Vec<_>>().join(" ");

    Some(Spot {
        spotter,
        frequency,
        dx,
        mode,
        signal,
        speed,
        comment,
        time,
    })
}

fn matches_callsign(value: &str, callsign: &str) -> bool {
    normalize_callsign(value) == callsign
}

fn contains_callsign(value: &str, callsign: &str) -> bool {
    value
        .split_whitespace()
        .any(|part| matches_callsign(part, callsign))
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
        )
        .expect("spot should parse");

        assert_eq!(
            spot,
            Spot {
                spotter: "SE5E-#".to_string(),
                frequency: "14042.00".to_string(),
                dx: "M0KNG".to_string(),
                mode: "CW".to_string(),
                signal: "16 dB".to_string(),
                speed: "19 WPM".to_string(),
                comment: "CQ".to_string(),
                time: "1513Z".to_string(),
            }
        );
    }

    #[test]
    fn ignores_non_spot_lines() {
        assert_eq!(parse_spot("Hello, OH1DQQ! Connected."), None);
    }

    #[test]
    fn logs_matching_dx_callsign() {
        let input = "DX de SE5E-#:   14042.00  OH1DQQ         CW    16 dB  19 WPM  CQ      1513Z\n\
                     DX de TF3Y-#:   21028.00  YU1YV          CW     6 dB  28 WPM  CQ      1513Z\n";
        let mut output = Vec::new();

        process_lines(BufReader::new(input.as_bytes()), "OH1DQQ", &mut output).unwrap();

        let output = String::from_utf8(output).unwrap();
        assert!(output.contains("OH1DQQ"));
        assert!(!output.contains("YU1YV"));
    }

    #[test]
    fn logs_matching_comment_callsign() {
        let input =
            "DX de SE5E-#:   14042.00  M0KNG          CW    16 dB  19 WPM  CQ OH1DQQ  1513Z\n";
        let mut output = Vec::new();

        process_lines(BufReader::new(input.as_bytes()), "OH1DQQ", &mut output).unwrap();

        assert!(!output.is_empty());
    }
}
