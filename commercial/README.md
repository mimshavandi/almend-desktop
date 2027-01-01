# commercial/

The paid features of Almend. Everything in this folder is under the Elastic License 2.0
([LICENSE](LICENSE)); everything outside it is under PolyForm Shield 1.0.0
([../LICENSE](../LICENSE)). [../docs/licensing.md](../docs/licensing.md) explains both.

## What is here

| Crate | What it does | Plan |
|---|---|---|
| `crates/dn-node` | The Almend Node: holds the device group, syncs with paired devices, runs background jobs and add-ons while your computer is away, and checks the licence before any of it runs. Also the desktop's Node role and the licence service client. | Pro |
| `crates/dn-app-install` | Install as app: the records of the apps a person installed from an artifact, the rules for an app's name and the strict `almend://app/<id>` link that opens one (ADR-0024 §5). The desktop app checks the licence before it calls in here (`desktop-node`'s `apps_entitlement`). | Paid |
| `crates/dn-connect` | Connect on the Node: the signed messages a paired desktop sends to add, remove and sign in to tool servers on the Node. | Pro |
| `crates/dn-sync-engine` | Sync with the Node: the session, the synced records and their sealing at rest, snapshots, the group's key, shared spaces, paused jobs, calls to the Node, the Node's requests on the paired channel (`node_wire`) and pairing through the Relay (`relay_pair`), the membership chain, the Node's side of pairing (`node_pairing`: the offer, the TLS acceptor, checking members and join requests) and the message-version gate. The free `dn-sync` keeps the protocol core (identity, the joining device's side of pairing, the pairing link and proof, the link to a Node, the channel and its handshake, devices) and every table's migration, so a database keeps one migration history in either build. | Pro |
| `crates/desktop-node` | The desktop app's Node features (`almend-desktop-node`): pairing with a Node, syncing with it, its add-ons and activity, Connect on the Node, this computer as the Node, and Settings › Plan. The app hands it its state through the `Host` trait. | Pro |
| `crates/dn-addon-consent` | Add-ons on a Node: the consent a paired desktop signs for a Node's add-on, the Node's checks of it, and the loader that applies it. The free `dn-addons` keeps the add-on host itself. | Pro |
| `crates/dn-node-cli` | `dn node`: the Node's command line and the Background model it loads, checked by `dn`'s own model checks. | Pro |

## Rules for this folder

- Every crate sets `license = "Elastic-2.0"` and `publish = false`, and every source file starts
  with `// SPDX-License-Identifier: Elastic-2.0`.
- Every entry point of a paid feature checks the licence before it runs. A new public function
  that does user-visible work names the entitlement that gates it, or says why it needs none.
  The device side (`dn-sync-engine`, `desktop-node`) works only with a Node, which checks it.
- Crates here may use the free crates in `../crates`. Free crates never use crates here; only
  the desktop app and `dn` do, through their `commercial` Cargo feature.

## Building without this folder

The desktop app and `dn` have a `commercial` feature, on by default. Without it no crate from
this folder is compiled in:

```sh
cargo build -p almend-desktop --no-default-features
cargo build -p dn --no-default-features
```

In such a build `dn` has no `node` command, the desktop app's Node and Plan commands answer
that the build doesn't include them, and the app leaves out Settings › Devices and Plan.
