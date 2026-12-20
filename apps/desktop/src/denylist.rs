//! The list of models Almend won't run (#1248). The list, its key and its check live in
//! `dn_models::denylist` so the command line and the Node enforce the same list; this app
//! only reads it. A list that doesn't check out blocks nothing and says so; there is no
//! unsigned fallback.

pub use dn_tools::blocked_models::{Status, StatusView, shipped as load};
