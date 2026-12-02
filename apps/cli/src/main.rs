//! The open-source `dn`: no add-ons (ADR-0013 §1).

use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    dn_cli::main_with_addons(Vec::new()).await
}
