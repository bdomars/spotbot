use crate::app::process_live_lines;
use crate::config::Config;
use std::io;
use tokio::io::{AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

pub(crate) async fn run_telnet(
    config: &Config,
    output: &mut (impl AsyncWrite + Unpin),
) -> io::Result<()> {
    let address = format!("{}:{}", config.host, config.port);
    eprintln!("connecting to {address}...");

    let mut stream = TcpStream::connect(&address).await?;
    stream.write_all(config.login_callsign.as_bytes()).await?;
    stream.write_all(b"\n").await?;
    stream.flush().await?;

    let reader = BufReader::new(stream);
    process_live_lines(reader, config, output).await
}
