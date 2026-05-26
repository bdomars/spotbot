# AGENTS.md

## Project Overview

Spotbot is a Rust terminal application for reading Reverse Beacon Network spot lines, filtering them, grouping related spots by DX callsign, and displaying/logging grouped results.

The app supports two input modes:

- Live telnet mode connects to `telnet.reversebeacon.net:7000`, logs in with the configured callsign, and shows an interactive Ratatui feed.
- Batch/file mode reads configured input all at once and prints completed groups in the same row style as the live feed.

## Important Files

- `src/main.rs`: startup wiring only. Parses CLI args, loads config, opens the log, and chooses file input vs telnet.
- `src/config.rs`: config defaults, TOML parsing, CLI args, callsign normalization, spot filtering.
- `src/spot.rs`: `Spot` model and Reverse Beacon spot line parser.
- `src/grouping.rs`: `SpotGroup`, `SpotGrouper`, and `GroupEvent`.
- `src/app.rs`: line processing loops, grouping pipeline, stdout/log output, live feed event loop.
- `src/telnet.rs`: telnet connection and login.
- `src/ui.rs`: interactive Ratatui/Crossterm terminal UI state, rendering, and keyboard input.
- `src/output.rs`: shared static text formatting for group headers, spot rows, frequency summaries, and completed batch output.
- `src/time.rs`: wall-clock timestamp helper.
- `config.toml`: local runtime configuration.
- `sample.telnet.log`: sample Reverse Beacon input for file-mode testing.

## Commands

Build:

```bash
cargo build
```

Run tests:

```bash
cargo test
```

Check formatting:

```bash
cargo fmt --check
```

Apply formatting:

```bash
cargo fmt
```

Run with default config:

```bash
cargo run
```

Run against the sample file:

```bash
cargo run -- --input sample.telnet.log
```

Run with an explicit config:

```bash
cargo run -- --config config.toml
```

## Behavior Notes

- Group timeout defaults to 300 seconds unless configured with `group_timeout_secs`.
- Groups are keyed by DX callsign.
- A group expires when elapsed time from `first_received_at_ms` is greater than the timeout.
- Batch mode collects expired and final groups, then prints/logs all completed groups once.
- Live mode updates the Ratatui feed as spots arrive and logs groups when they expire or when the feed finishes.
- Filtering combines configured callsigns and frequency ranges. Empty filter lists mean “match all.”
- Modes in frequency ranges are normalized to uppercase.
- Callsigns are trimmed, stripped of surrounding non-callsign punctuation, and uppercased.

## Testing Notes

- Tests live beside the modules they exercise.
- `process_lines_with_clock` exists so tests can inject deterministic timestamps for grouping and timeout behavior.
- Current expected verification before handing off changes:

```bash
cargo fmt --check
cargo test
```

## Development Preferences

- Keep `main.rs` as orchestration only.
- Keep parser logic in `spot.rs`; filtering belongs to config/app flow.
- Keep terminal interaction in `ui.rs`; reusable text formatting belongs in `output.rs`.
- Prefer `pub(crate)` visibility for internal cross-module APIs.
- Do not commit generated logs such as `spots.log`.
