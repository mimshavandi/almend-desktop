//! `dn node`, with the `commercial` feature: the command itself is in `dn-node-cli`
//! (commercial/); this hands it `dn`'s model checks, so a Node chooses and loads its
//! Background model exactly as `dn run` checks a model.

use dn_node_cli::{CliModels, ModelLoader, PrepareError};
use dn_plugin_api::BoxFuture;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub type NodeCmd = dn_node_cli::NodeCmd<crate::Accept>;

/// `dn`'s model resolution and checks.
pub struct DnModels;

impl ModelLoader for DnModels {
    fn resolve(&self, model: &str) -> Result<PathBuf, String> {
        crate::resolve_model(model)
    }

    fn prepare_load<'a>(
        &'a self,
        path: &'a Path,
        accept_warnings: bool,
    ) -> BoxFuture<'a, Result<dn_inference::LoadOptions, PrepareError>> {
        Box::pin(async move {
            let accept = crate::Accept {
                warnings: accept_warnings,
                templates: Vec::new(),
            };
            let checked = crate::check_model_offline(path, &accept)
                .await
                .map_err(PrepareError::Check)?;
            let (mut opts, _) = crate::LoadArgs::default()
                .auto_options(path)
                .map_err(PrepareError::Options)?;
            checked
                .confirm_load(&mut opts)
                .map_err(PrepareError::Confirm)?;
            Ok(opts)
        })
    }
}

impl CliModels for DnModels {
    type Accept = crate::Accept;

    fn accepts_warnings(accept: &crate::Accept) -> bool {
        accept.warnings
    }

    fn check<'a>(
        &'a self,
        path: &'a Path,
        accept: &'a crate::Accept,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move { crate::check_model(path, accept).await.map(|_| ()) })
    }
}

pub async fn command(
    cmd: NodeCmd,
    addons: Vec<Arc<dyn dn_plugin_api::Plugin>>,
) -> Result<(), String> {
    dn_node_cli::command(cmd, addons, Arc::new(DnModels)).await
}
