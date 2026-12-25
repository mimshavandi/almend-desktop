//! The one list of network addresses the app must not reach on a model's or a page's say-so
//! (#369): the egress proxy of sandboxed servers (`dn-sandbox`) and the page fetcher
//! (`dn-web`) both use [`check_public`]. Nothing here touches the network.

#![forbid(unsafe_code)]

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Why `ip` is refused, or `Ok` for a public unicast address.
///
/// - **IPv4:** this-network 0/8, private 10/8, 172.16/12 and 192.168/16, CGNAT 100.64/10,
///   loopback 127/8, link-local 169.254/16 (cloud metadata), IETF assignments 192.0.0/24,
///   the documentation and benchmarking ranges, the 6to4 relay 192.88.99/24, multicast
///   224/4 and reserved 240/4 (with broadcast).
/// - **IPv6:** unspecified and loopback; IPv4-mapped, IPv4-translated and IPv4-compatible
///   addresses are checked as the IPv4 address inside; NAT64 64:ff9b::/32 and 6to4 2002::/16
///   are refused outright; discard 100::/64, special-purpose 2001::/23 (Teredo and
///   others), documentation 2001:db8::/32, unique-local fc00::/7, link-local fe80::/10,
///   site-local fec0::/10 and multicast ff00::/8.
pub fn check_public(ip: IpAddr) -> Result<(), &'static str> {
    match ip {
        IpAddr::V4(v4) => check_v4(v4),
        IpAddr::V6(v6) => check_v6(v6),
    }
}

fn v4_in(ip: Ipv4Addr, net: [u8; 4], bits: u32) -> bool {
    let mask = if bits == 0 {
        0
    } else {
        u32::MAX << (32 - bits)
    };
    (u32::from(ip) & mask) == (u32::from(Ipv4Addr::from(net)) & mask)
}

fn v6_in(ip: Ipv6Addr, net: Ipv6Addr, bits: u32) -> bool {
    let mask = if bits == 0 {
        0
    } else {
        u128::MAX << (128 - bits)
    };
    (u128::from(ip) & mask) == (u128::from(net) & mask)
}

/// Checks one IPv4 address.
fn check_v4(ip: Ipv4Addr) -> Result<(), &'static str> {
    const RANGES: &[([u8; 4], u32, &str)] = &[
        ([0, 0, 0, 0], 8, "a \"this network\" address"),
        ([10, 0, 0, 0], 8, "a private-network address"),
        ([100, 64, 0, 0], 10, "a carrier-grade NAT address"),
        ([127, 0, 0, 0], 8, "this computer (loopback)"),
        (
            [169, 254, 0, 0],
            16,
            "a link-local address (such as cloud metadata)",
        ),
        ([172, 16, 0, 0], 12, "a private-network address"),
        ([192, 0, 0, 0], 24, "a reserved address"),
        ([192, 0, 2, 0], 24, "a documentation address"),
        ([192, 88, 99, 0], 24, "a reserved address"),
        ([192, 168, 0, 0], 16, "a private-network address"),
        ([198, 18, 0, 0], 15, "a benchmarking address"),
        ([198, 51, 100, 0], 24, "a documentation address"),
        ([203, 0, 113, 0], 24, "a documentation address"),
        ([224, 0, 0, 0], 4, "a multicast address"),
        ([240, 0, 0, 0], 4, "a reserved address"),
    ];
    match RANGES.iter().find(|(net, bits, _)| v4_in(ip, *net, *bits)) {
        Some((_, _, why)) => Err(*why),
        None => Ok(()),
    }
}

/// The IPv4 address inside an IPv6 address's last 32 bits.
fn low_v4(ip: Ipv6Addr) -> Ipv4Addr {
    Ipv4Addr::from((u128::from(ip) & 0xffff_ffff) as u32)
}

/// Checks one IPv6 address.
fn check_v6(ip: Ipv6Addr) -> Result<(), &'static str> {
    const fn net(a: u16, b: u16) -> Ipv6Addr {
        Ipv6Addr::new(a, b, 0, 0, 0, 0, 0, 0)
    }
    const MAPPED: Ipv6Addr = Ipv6Addr::new(0, 0, 0, 0, 0, 0xffff, 0, 0);
    const TRANSLATED: Ipv6Addr = Ipv6Addr::new(0, 0, 0, 0, 0xffff, 0, 0, 0);
    const COMPATIBLE: Ipv6Addr = Ipv6Addr::UNSPECIFIED;
    const RANGES: &[(Ipv6Addr, u32, &str)] = &[
        (
            net(0x64, 0xff9b),
            32,
            "a NAT64 address (it hides an IPv4 address behind a translator the app can't vouch for)",
        ),
        (
            net(0x2002, 0),
            16,
            "a 6to4 address (it hides an IPv4 address behind a relay the app can't vouch for)",
        ),
        (net(0x100, 0), 64, "a discard address"),
        (
            net(0x2001, 0),
            23,
            "a special-purpose address (such as a Teredo tunnel)",
        ),
        (net(0x2001, 0xdb8), 32, "a documentation address"),
        (
            net(0xfc00, 0),
            7,
            "a private-network (unique-local) address",
        ),
        (net(0xfe80, 0), 10, "a link-local address"),
        (net(0xfec0, 0), 10, "a site-local address"),
        (net(0xff00, 0), 8, "a multicast address"),
    ];
    if ip.is_unspecified() {
        return Err("an unspecified address");
    }
    if ip.is_loopback() {
        return Err("this computer (loopback)");
    }
    // Addresses that carry an IPv4 address: checked as that address.
    if [MAPPED, TRANSLATED, COMPATIBLE]
        .into_iter()
        .any(|n| v6_in(ip, n, 96))
    {
        return check_v4(low_v4(ip));
    }
    match RANGES.iter().find(|(n, bits, _)| v6_in(ip, *n, *bits)) {
        Some((_, _, why)) => Err(*why),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v4(s: &str) -> Result<(), &'static str> {
        check_public(s.parse().unwrap())
    }

    #[test]
    fn non_public_ipv4_is_refused() {
        for s in [
            "0.0.0.0",
            "10.1.2.3",
            "100.64.0.1",
            "100.127.255.255",
            "127.0.0.1",
            "127.255.255.254",
            "169.254.169.254",
            "172.16.0.1",
            "172.31.255.255",
            "192.0.0.8",
            "192.0.2.1",
            "192.88.99.1",
            "192.168.1.1",
            "198.18.0.1",
            "198.19.255.255",
            "198.51.100.7",
            "203.0.113.9",
            "224.0.0.1",
            "239.255.255.250",
            "240.0.0.1",
            "255.255.255.255",
        ] {
            assert!(v4(s).is_err(), "{s} was allowed");
        }
        assert_eq!(
            v4("169.254.169.254"),
            Err("a link-local address (such as cloud metadata)")
        );
    }

    #[test]
    fn public_ipv4_is_allowed_including_the_edges_of_blocked_ranges() {
        for s in [
            "1.1.1.1",
            "8.8.8.8",
            "93.184.216.34",
            "100.63.255.255",
            "100.128.0.0",
            "172.15.255.255",
            "172.32.0.0",
            "192.167.255.255",
            "192.169.0.0",
            "223.255.255.255",
        ] {
            assert_eq!(v4(s), Ok(()), "{s} was refused");
        }
    }

    #[test]
    fn non_public_ipv6_is_refused_including_ipv4_inside_it() {
        for s in [
            "::",
            "::1",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "::ffff:10.0.0.1",
            "::127.0.0.1",
            "::ffff:0:7f00:1",
            "64:ff9b::a9fe:a9fe",
            "64:ff9b:1::1",
            "100::1",
            "2001::1",
            "2001:db8::1",
            "2002:7f00:0001::1",
            "2002:c0a8:0101::1",
            "fc00::1",
            "fd12:3456::1",
            "fe80::1",
            "fec0::1",
            "ff02::1",
        ] {
            assert!(check_public(s.parse().unwrap()).is_err(), "{s} was allowed");
        }
    }

    #[test]
    fn nat64_and_6to4_are_refused_even_for_a_public_ipv4_inside() {
        for s in [
            "64:ff9b::808:808",
            "2002:0808:0808::1",
            "2001:0:4136:e378:8000:63bf:3fff:fdd2",
        ] {
            assert!(check_public(s.parse().unwrap()).is_err(), "{s} was allowed");
        }
    }

    #[test]
    fn a_table_of_spellings_gives_the_same_answer_through_is_ok() {
        for (s, ok) in [
            ("8.8.8.8", true),
            ("::ffff:8.8.8.8", true),
            ("::ffff:127.0.0.1", false),
            ("::ffff:0:10.0.0.1", false),
            ("::10.0.0.1", false),
            ("64:ff9b::808:808", false),
            ("2002:808:808::1", false),
            ("2606:4700::1111", true),
            ("fd00::1", false),
            ("::1", false),
        ] {
            let ip: std::net::IpAddr = s.parse().unwrap();
            assert_eq!(check_public(ip).is_ok(), ok, "{s}");
        }
    }

    #[test]
    fn nat64_says_why() {
        let e = check_public("64:ff9b::808:808".parse().unwrap()).unwrap_err();
        assert!(e.contains("NAT64") && e.contains("hides an IPv4"), "{e}");
    }

    #[test]
    fn public_ipv6_is_allowed() {
        for s in [
            "2606:4700:4700::1111",
            "2a00:1450:4001:80b::200e",
            "::ffff:8.8.8.8",
        ] {
            assert_eq!(check_public(s.parse().unwrap()), Ok(()), "{s} was refused");
        }
    }
}
