//! ADR-0022: a tagged server's tools give their origin, by capability id or by the name the
//! model uses; other servers and unknown tools give none.

mod common;

use common::{executor, fixture_server_path};
use dn_core::origin::OriginId;
use dn_tools::{McpClient, McpServerConfig, MemorySecretStore};
use std::collections::HashMap;
use std::sync::Arc;

#[tokio::test(flavor = "multi_thread")]
async fn a_tagged_servers_tools_give_its_origin() {
    let (ex, _rx) = executor();
    ex.add_server(
        McpClient::new(
            McpServerConfig::stdio("fixture", fixture_server_path().to_string_lossy(), vec![])
                .unsandboxed(),
            Arc::new(MemorySecretStore::new()),
        )
        .unwrap(),
    )
    .await
    .unwrap();
    let echo = ex
        .capabilities()
        .into_iter()
        .find(|c| c.spec.id == "mcp.fixture.echo")
        .unwrap();
    assert_eq!(ex.origin_for("mcp.fixture.echo"), None, "not tagged yet");

    let origin = OriginId::new("mcp:fixture").unwrap();
    ex.set_tagged_servers(HashMap::from([("fixture".to_string(), origin.clone())]));
    assert_eq!(ex.origin_for("mcp.fixture.echo"), Some(origin.clone()));
    assert_eq!(
        ex.origin_for(&echo.llm_name),
        Some(origin),
        "by the model's name too"
    );
    assert_eq!(ex.origin_for("mcp.other.echo"), None);
    assert_eq!(ex.origin_for("search_chats"), None);

    ex.set_tagged_servers(HashMap::new());
    assert_eq!(
        ex.origin_for("mcp.fixture.echo"),
        None,
        "replaced, not added to"
    );
}
