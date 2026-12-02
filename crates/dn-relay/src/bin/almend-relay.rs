//! `almend-relay`: runs the Relay server (ADR-0016). Behind a reverse proxy that ends TLS.
//!
//! ```text
//! almend-relay --db /var/lib/almend-relay/relay.sqlite3 --listen 127.0.0.1:8787
//! ```

use dn_relay::server::{Config, run};
use std::path::PathBuf;
use std::process::ExitCode;

fn usage() -> ExitCode {
    eprintln!(
        "Usage: almend-relay --db <file> [--listen <addr:port>] [--no-proxy]\n\
         \n\
         --db       the SQLite file (made if it doesn't exist)\n\
         --listen   where to listen; default 127.0.0.1:8787\n\
         --no-proxy treat the connection's own address as the sender's. Without it, a\n\
         \x20          request from this machine is taken to come through the reverse proxy,\n\
         \x20          which names the sender in X-Forwarded-For."
    );
    ExitCode::from(2)
}

#[tokio::main]
async fn main() -> ExitCode {
    let mut db: Option<PathBuf> = None;
    let mut listen = "127.0.0.1:8787".to_owned();
    let mut proxy = true;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--db" => db = args.next().map(PathBuf::from),
            "--listen" => match args.next() {
                Some(v) => listen = v,
                None => return usage(),
            },
            "--no-proxy" => proxy = false,
            _ => return usage(),
        }
    }
    let (Some(db), Ok(listen)) = (db, listen.parse()) else {
        return usage();
    };
    match run(Config::new(db, listen, proxy)).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("almend-relay: {e}");
            ExitCode::FAILURE
        }
    }
}
