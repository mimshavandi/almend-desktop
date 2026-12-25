//! Which addresses a fetch may reach (#369).
//!
//! A page the model asks for must not be a way into the user's own network or the machine
//! itself: a router's admin page, a service on `localhost`, the cloud metadata address
//! (169.254.169.254) on a Node in the cloud, another device on the LAN. So every address a
//! host resolves to is checked, and only public unicast addresses are kept:
//!
//! The ranges are listed on `dn_sandbox::egress::check_public`, which the egress proxy
//! shares, so there is one list.
//!
//! [`GuardResolver`] does this at DNS time and hands the HTTP client only the addresses
//! it kept, so the connection goes to an address that was checked; there is no second
//! lookup to race. A URL whose host is an IP literal skips DNS, so the fetcher checks it
//! with [`check`] itself, on the first request and on every redirect.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

/// Why an address is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Blocked(pub &'static str);

impl std::fmt::Display for Blocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

/// Checks one address: `Ok` only for a public unicast address (the rules live in
/// `dn_sandbox::egress::check_public`, shared with the egress proxy).
pub fn check(ip: IpAddr) -> Result<(), Blocked> {
    dn_sandbox::egress::check_public(ip).map_err(Blocked)
}
/// The host could only be reached on addresses [`check`] refuses.
#[derive(Debug, thiserror::Error)]
#[error("{host} is {reason}, which pages can't be fetched from")]
pub struct BlockedHost {
    pub host: String,
    pub reason: Blocked,
}

/// Looks a host name up. The default is the system's resolver; tests give their own.
pub type Lookup = Arc<dyn Fn(String) -> reqwest::dns::Resolving + Send + Sync>;

/// A DNS resolver for the HTTP client that keeps only addresses [`check`] allows.
pub struct GuardResolver {
    lookup: Lookup,
}

impl GuardResolver {
    /// Resolves with the system's resolver.
    pub fn system() -> Self {
        Self {
            lookup: Arc::new(|host: String| {
                Box::pin(async move {
                    let addrs: Vec<SocketAddr> =
                        tokio::net::lookup_host((host.as_str(), 0)).await?.collect();
                    let addrs: reqwest::dns::Addrs = Box::new(addrs.into_iter());
                    Ok(addrs)
                })
            }),
        }
    }

    /// Resolves with `lookup` (tests).
    pub fn with_lookup(lookup: Lookup) -> Self {
        Self { lookup }
    }
}

impl reqwest::dns::Resolve for GuardResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        let lookup = (self.lookup)(host.clone());
        Box::pin(async move {
            let mut first_refusal = None;
            let kept: Vec<SocketAddr> = lookup
                .await?
                .filter(|a| match check(a.ip()) {
                    Ok(()) => true,
                    Err(why) => {
                        first_refusal.get_or_insert(why);
                        false
                    }
                })
                .collect();
            if kept.is_empty() {
                let reason = first_refusal.unwrap_or(Blocked("not found"));
                return Err(Box::new(BlockedHost { host, reason }) as _);
            }
            let addrs: reqwest::dns::Addrs = Box::new(kept.into_iter());
            Ok(addrs)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed(addrs: Vec<&'static str>) -> GuardResolver {
        GuardResolver::with_lookup(Arc::new(move |_| {
            let a: Vec<SocketAddr> = addrs.iter().map(|s| s.parse().unwrap()).collect();
            Box::pin(async move {
                let a: reqwest::dns::Addrs = Box::new(a.into_iter());
                Ok(a)
            })
        }))
    }

    async fn resolve(r: &GuardResolver, host: &str) -> Result<Vec<SocketAddr>, String> {
        use reqwest::dns::Resolve;
        let name: reqwest::dns::Name = host.parse().unwrap();
        r.resolve(name)
            .await
            .map(|a| a.collect())
            .map_err(|e| e.to_string())
    }

    #[tokio::test]
    async fn the_resolver_keeps_only_public_addresses() {
        let r = fixed(vec!["10.0.0.5:0", "93.184.216.34:0", "[::1]:0"]);
        assert_eq!(
            resolve(&r, "mixed.example").await.unwrap(),
            vec!["93.184.216.34:0".parse::<SocketAddr>().unwrap()]
        );
        let r = fixed(vec!["169.254.169.254:0"]);
        let e = resolve(&r, "metadata.example").await.unwrap_err();
        assert!(
            e.contains("metadata.example is a link-local address"),
            "{e}"
        );
    }
}
