use super::*;

#[test]
fn parses_toml_config() {
    let parsed = toml::from_str::<ConfigFile>(
        r#"
login_callsign = "oh1dqq"
output_path = "rbn.log"
callsigns = ["oh1dqq", "k1abc"]

[[frequency_ranges]]
min_khz = 14000.0
max_khz = 14150.0
modes = ["cw"]
"#,
    )
    .unwrap();

    assert_eq!(parsed.login_callsign.as_deref(), Some("oh1dqq"));
    assert_eq!(parsed.output_path.as_deref(), Some("rbn.log"));
    assert_eq!(parsed.callsigns.unwrap().len(), 2);
    assert_eq!(parsed.frequency_ranges.unwrap()[0].modes, vec!["cw"]);
}

#[test]
fn accepts_log_path_as_output_path_alias() {
    let parsed = toml::from_str::<ConfigFile>(
        r#"
login_callsign = "oh1dqq"
log_path = "rbn.log"
"#,
    )
    .unwrap();

    assert_eq!(parsed.log_path.as_deref(), Some("rbn.log"));
}
