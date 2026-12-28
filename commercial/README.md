# commercial/

The paid features of Almend. Everything in this folder is under the Elastic License 2.0
([LICENSE](LICENSE)); everything outside it is under PolyForm Shield 1.0.0
([../LICENSE](../LICENSE)). [../docs/licensing.md](../docs/licensing.md) explains both.

## What is here

| Crate | What it does | Plan |
|---|---|---|
| `crates/dn-node` | The Almend Node: holds the device group, syncs with paired devices, runs background jobs and add-ons while your computer is away, and checks the licence before any of it runs. Also the desktop's Node role and the licence service client. | Pro |
| `crates/dn-connect` | Connect on the Node: the signed messages a paired desktop sends to add, remove and sign in to tool servers on the Node. | Pro |

## Rules for this folder

- Every crate sets `license = "Elastic-2.0"` and `publish = false`, and every source file starts
  with `// SPDX-License-Identifier: Elastic-2.0`.
- Every entry point of a paid feature checks the licence before it runs. A new public function
  that does user-visible work names the entitlement that gates it, or says why it needs none.
- Crates here may use the free crates in `../crates`. Free crates never use crates here; only
  the desktop app and `dn` do, through their `commercial` Cargo feature.

## Building without this folder

The desktop app and `dn` have a `commercial` feature, on by default. Without it no crate from
this folder is compiled in:

```sh
cargo build -p almend-desktop --no-default-features
cargo build -p dn --no-default-features
```

In such a build `dn` has no `node` command, and the desktop app's Plan, Node role and Node
Connect commands answer that the build doesn't include them.
