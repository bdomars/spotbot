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
#[path = "spot_tests.rs"]
mod spot_tests;
