//! Asks the runtime of this data folder one method, as JSON:
//! `cargo run -p multibot-client --example ask -- state '[]'`.

use futures::StreamExt as _;
use multibot_client::{connect::data_folder, install, io};
use serde_json::Value;

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let method = args.next().unwrap_or_else(|| "state".into());
    let input = serde_json::from_str(&args.next().unwrap_or_else(|| "[]".into()))?;
    let options = install::Options {
        client: "Multibots example".into(),
        channel: "stable",
        release: None,
        runtime: std::env::var("MULTIBOTS_RUNTIME")
            .unwrap_or_default()
            .split_whitespace()
            .map(Into::into)
            .collect(),
    };
    io().block_on(async {
        println!("{}", data_folder().display());
        let (connection, mut events) =
            install::ensure(&options, None, |progress| println!("{progress:?}")).await?;
        let answer: Value = connection.ask(&method, input).await?;
        println!("{answer:#}");
        while let Ok(Some(event)) =
            tokio::time::timeout(std::time::Duration::from_millis(500), events.next()).await
        {
            println!("{event:?}");
        }
        Ok(())
    })
}
