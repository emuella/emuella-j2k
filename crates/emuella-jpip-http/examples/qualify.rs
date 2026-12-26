//! Fetch one or more explicit windows on a loopback target without a discovery
//! request. Report cumulative counters on stderr and the rebuilt codestream on
//! stdout. See docs/jpip-qualification.md for the independent comparisons.
use emuella_j2k::DataBinRebuild;
use emuella_jpip::{Query, QueryLimits, StreamKind};
use emuella_jpip_http::{Client, ClientOptions};
use std::{
    env,
    error::Error,
    io::{self, Write},
    time::{Duration, Instant},
};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args().skip(1);
    let port: u16 = args.next().ok_or("expected port")?.parse()?;
    let host = if port == 80 {
        "127.0.0.1".to_owned()
    } else {
        format!("127.0.0.1:{port}")
    };
    let mut options = ClientOptions::default();
    options.form = match args.next().as_deref() {
        Some("jpp") => StreamKind::Jpp,
        Some("jpt") => StreamKind::Jpt,
        _ => return Err("expected jpp or jpt".into()),
    };
    let target = args.next().ok_or("expected target")?;
    let mut client = Client::new(&format!("http://{host}/{target}"), options)?;
    client.finish_by(Some(Instant::now() + Duration::from_secs(5)));
    let result = fetch(&mut client, args);
    client.close();
    result
}

fn fetch(client: &mut Client, windows: impl Iterator<Item = String>) -> Result<(), Box<dyn Error>> {
    for window in windows {
        let query = Query::parse(&window, &QueryLimits::default())?;
        loop {
            if client.requests_sent() >= 32 {
                return Err("too many requests".into());
            }
            let fetched = client.fetch(&query)?;
            eprintln!(
                "{} {} {} {}",
                client.requests_sent(),
                client.bytes_received(),
                client.cache().bytes(),
                fetched.end.code()
            );
            if fetched.is_complete() {
                break;
            }
        }
    }
    let DataBinRebuild::Rebuilt(image) = client.codestream()? else {
        return Err("incomplete headers".into());
    };
    io::stdout().lock().write_all(&image.bytes)?;
    Ok(())
}
