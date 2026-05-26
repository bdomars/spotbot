mod app;
mod config;
mod grouping;
mod output;
mod spot;
mod telnet;
mod time;
mod ui;

use app::process_lines;
use config::{CliArgs, Config, usage};
use std::env;
use std::io;
use telnet::run_telnet;
use tokio::fs::{File, OpenOptions};
use tokio::io::{AsyncWrite, BufReader};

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

    let mut output = open_output(config.output_path.as_deref()).await?;

    if let Some(input_path) = &config.input_path {
        let file = File::open(input_path).await?;
        let reader = BufReader::new(file);
        process_lines(reader, &config, &mut output).await
    } else {
        run_telnet(&config, &mut output).await
    }
}

async fn open_output(path: Option<&str>) -> io::Result<Box<dyn AsyncWrite + Unpin>> {
    let Some(path) = path else {
        return Ok(Box::new(tokio::io::sink()));
    };

    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .await?;
    Ok(Box::new(file))
}
