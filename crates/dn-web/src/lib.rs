//! dn-web: web search and page fetching for the engine (#369).
//!
//! Every request goes from the user's device or Node, with the user's own keys; there is no
//! Almend proxy.
//!
//! - [`guard`]: which addresses a fetch may reach. Loopback, private, link-local (cloud
//!   metadata), CGNAT and other non-public ranges are refused, for IPv4 and IPv6, at DNS
//!   resolution time, so the client connects only to addresses that were checked.
//! - [`fetch`]: the [`Fetcher`]: an honest user agent, redirects re-checked
//!   hop by hop, time and size caps, allowed content types, and a per-host rate limit.
//!
//! - [`page`]: a fetched page as a map of its sections, then one section, kept for an hour.
//!
//! - [`search`]: web search behind one interface; SearXNG at the person's own address.
//!
//! robots.txt and search backends that need a key come later (#369).

pub mod fetch;
pub mod guard;
pub mod page;
mod rate;
pub mod search;

pub use fetch::{FetchError, Fetched, Fetcher, FetcherConfig};
pub use page::{Page, PageCache};
