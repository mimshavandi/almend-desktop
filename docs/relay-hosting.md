# Running the Almend Relay

The Relay is a small mailbox service ([ADR-0016](adr/0016-demios-relay.md)). Today it carries only pairing and approvals. It holds encrypted messages it can't read.

## Build

```sh
cargo build --release -p dn-relay --features server
# the binary: target/release/almend-relay
```

## Run on a server

1. A small Linux server with ports 80 and 443 open and a DNS name pointing at it.
2. Install Caddy, and put [`packaging/relay/Caddyfile`](../packaging/relay/Caddyfile) at `/etc/caddy/Caddyfile` with your name in it. Caddy gets the certificate.
3. Copy `almend-relay` to `/usr/local/bin`, create the user (`useradd --system --no-create-home almend-relay`) and install [`packaging/relay/almend-relay.service`](../packaging/relay/almend-relay.service). Then `systemctl enable --now almend-relay`.

The Caddyfile also cuts off slow clients (10 seconds for the headers and for the body) and caps request bodies at 1100 KiB; the Relay enforces its own message sizes and a 10-second body time too. The server listens on `127.0.0.1:8787` only. It reads the sender's address from `X-Forwarded-For` only for requests that come from the same machine (Caddy); run with `--no-proxy` if there is no proxy.

## What it keeps, and what it doesn't

- The database holds encrypted messages, random message numbers, their size and arrival time, and each mailbox's limits.
- It never stores sender addresses. The rate limiter keeps a scrambled version in memory for a day.
- The Caddyfile turns off both the site's access log and Caddy's own log (which would otherwise name addresses in TLS and proxy errors), and the service file sends the Relay's normal output nowhere (only a crash message reaches the journal). Don't add logging back; also check that the journal keeps nothing from Caddy that names an address.
- The database needs no backup: messages are short-lived, and a device that missed one catches up directly.

## Limits

The Relay counts requests by sender address: an IPv4 address, or an IPv6 /64, and also by network block (an IPv4 /24, an IPv6 /48) for the share of its replay cache. That stops one machine or one network from using up what others need, and the part of the cache reserved for mailboxes that already exist keeps their owners working. It can't stop an attacker who has a large pool of different IPv4 addresses (a proxy network); that kind of flood is for the host's network protection, not the Relay.

The defaults are ADR-0016 §5's and are set in `dn_relay::limits::Limits`.
