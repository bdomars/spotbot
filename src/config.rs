use crate::spot::Spot;
use serde::Deserialize;
use std::io;

pub(crate) const DEFAULT_HOST: &str = "telnet.reversebeacon.net";
pub(crate) const DEFAULT_PORT: u16 = 7000;
pub(crate) const DEFAULT_LOG_PATH: &str = "spots.log";
pub(crate) const DEFAULT_CONFIG_PATH: &str = "config.toml";
pub(crate) const DEFAULT_GROUP_TIMEOUT_MS: u128 = 300_000;

#[derive(Debug)]
pub(crate) struct Config {
    pub(crate) login_callsign: String,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) log_path: String,
    pub(crate) input_path: Option<String>,
    pub(crate) group_timeout_ms: u128,
    pub(crate) callsigns: Vec<String>,
    pub(crate) frequency_ranges: Vec<FrequencyRange>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub(crate) struct FrequencyRange {
    pub(crate) min_khz: f64,
    pub(crate) max_khz: f64,
    #[serde(default)]
    pub(crate) modes: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ConfigFile {
    pub(crate) login_callsign: Option<String>,
    pub(crate) host: Option<String>,
    pub(crate) port: Option<u16>,
    pub(crate) log_path: Option<String>,
    pub(crate) input_path: Option<String>,
    pub(crate) group_timeout_secs: Option<u64>,
    pub(crate) callsigns: Option<Vec<String>>,
    pub(crate) frequency_ranges: Option<Vec<FrequencyRange>>,
}

#[derive(Debug)]
pub(crate) struct CliArgs {
    pub(crate) config_path: String,
    pub(crate) input_path: Option<String>,
}

impl CliArgs {
    pub(crate) fn from_args(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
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
    pub(crate) async fn load(cli_args: &CliArgs) -> Result<Self, String> {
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

    pub(crate) fn matches_spot(&self, spot: &Spot) -> bool {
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

pub(crate) fn usage() -> &'static str {
    "Usage: spotbot [--config PATH] [--input PATH]\n\
     \n\
     Examples:\n\
       spotbot\n\
       spotbot --config config.toml\n\
       spotbot --input sample.telnet.log"
}

pub(crate) fn normalize_callsign(value: &str) -> String {
    value
        .trim()
        .trim_matches(|ch: char| !ch.is_ascii_alphanumeric() && ch != '/')
        .to_ascii_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
