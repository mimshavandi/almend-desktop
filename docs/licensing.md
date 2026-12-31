# Licensing: what you may do with Almend

Almend's code is all public. It is under two licences, split by folder:

| Folder | Licence | In short |
|---|---|---|
| Everything outside `commercial/` | [PolyForm Shield 1.0.0](../LICENSE) | Read, build, change and use it, for anything except a product that competes with Almend. |
| `commercial/` | [Elastic License 2.0](../commercial/LICENSE) | The paid features. Read, use, change and pass them on. Don't offer a substantial set of their features to others as a hosted service, and don't get around the licence key or remove what it protects. |

This page explains the licences in plain words. It doesn't replace them: if this page and a licence differ, the licence applies. It isn't legal advice.

Versions published up to and including v0.1.0-preview.8cd482c were released under the Apache License 2.0 and stay available under it. Code already published under PolyForm Shield stays available under it in those versions. Third-party components keep their own licences; the app lists them in **Settings › About › Help and legal › Open-source licences**.

## The two licences

**PolyForm Shield 1.0.0** covers the app, the `dn` command-line tool, the shared crates, the Relay client and server, the share viewer, the licence check and the add-on interface. You may use, copy, change and pass on this code for any purpose except providing a product that competes with Almend.

**The Elastic License 2.0** covers the paid features in `commercial/`: the parts of the Pro plan you pay for (the Node, which holds your devices together, syncs with them and keeps working while your computer is off), the Mesh plan's team features and organisation features. You may read, use, copy, change and pass on this code, with three limits:

1. You may not provide it to others as a hosted or managed service that gives them a substantial set of its features.
2. You may not move, change, disable or get around the licence key, or remove or hide anything the key protects.
3. You may not remove licensing, copyright or other notices.

**The licence key** is a signed licence file, checked on your device without contacting anyone. Paid features are switched off until a valid licence turns them on. When a licence ends, those features pause; your data is never deleted or locked, and you can still view, export and delete it.

**The name and logo** are covered by neither licence. See [TRADEMARKS.md](../TRADEMARKS.md).

## Examples

### Using Almend at work

You may use Almend at work, in a company of any size, for your own work and your team's. The free features need no licence. The paid features stay switched off until a valid licence key turns them on, the same as at home, and you may not get around that.

### Building on the free code

You may take code from outside `commercial/`, change it, and use it in your own project, including a paid one, as long as your project doesn't compete with Almend. Keep the licence and its notices with the code you pass on. Code from `commercial/` may be reused only under the Elastic License 2.0, including its key and hosted-service limits, not under PolyForm Shield.

### Running the Relay inside your company

The Relay server is free code. A company may run it on its own servers for its own staff without a licence, because that isn't a competing product. Using it to provide a product that competes with Almend, such as offering a hosted Relay to other organisations, isn't allowed under PolyForm Shield. Team and organisation features built around the Relay are in `commercial/`, under the Elastic License 2.0, and stay switched off until a licence key turns them on.

### Offering Almend as a hosted service

You may not offer the paid features as a hosted or managed service to others (Elastic License 2.0), and you may not offer the free code as a service that competes with Almend (PolyForm Shield). Running Almend for your own organisation on your own servers is fine.

### Removing a licence check

You may not move, change, disable or get around the licence key functionality in `commercial/`, or remove or hide anything it protects. If you don't want the paid code at all, build without it (below): that is allowed, and leaves only free code.

### Packaging Almend for a distribution

You may package Almend for a Linux distribution, a package manager or your organisation's internal software catalogue, within the licences:

- Ship both licence files and keep every notice. If you changed code in `commercial/`, say so in a prominent notice in your package, as the Elastic License 2.0 requires.
- A package you build from source needs another name and logo unless the publisher has agreed otherwise; see [TRADEMARKS.md](../TRADEMARKS.md).
- You may include the paid code (switched off until a licence key turns it on), or leave it out.

### Building without the paid code

Release builds include the code in `commercial/`, switched off until a licence turns it on. The desktop app and `dn` have a Cargo feature, `commercial`, that is on by default. Building with `--no-default-features` and without `commercial` gives a build that contains no code from `commercial/` at all, only PolyForm Shield code. In such a build `dn` has no `node` command, and the app's paid screens don't appear. Both builds are tested.

The Node was free code under PolyForm Shield in the versions published before it moved into `commercial/`; those versions stay available under PolyForm Shield.

## What counts as competing

This section explains how we read the PolyForm Shield licence. It is not part of the licence and doesn't change it. The licence text in the repository on GitHub (`LICENSE`, and `commercial/LICENSE` for the paid features) is the legal reference; if this section and a licence differ, the licence applies.

PolyForm Shield lets you use the free code for any purpose except providing a product that competes with Almend, or with another product its publisher offers using the code. The licence says products compete even when they are free, run on a different platform or are written in a different language.

**Usually fine:**

- Using Almend for your own work or your company's, at any size.
- Changing the code for yourself or your team, for example to fix a bug or add a setting.
- Building an internal tool for your organisation on the code.
- Writing an add-on that works with Almend through the add-on interface.
- Using a piece of the code inside a product that does something different, for example a game or an accounting tool that runs a model.
- Packaging Almend for a Linux distribution or an internal software catalogue.
- Teaching, studying and research.

**Not allowed:**

- Publishing the app, or a rebranded copy of it, as your own AI desktop app, even for free.
- Offering an AI chat or workspace service to others that is built on this code.
- Selling or giving away a product built on this code whose main purpose is to replace Almend or one of its parts, such as its model runner or its Relay.

**Not sure?** Write to hello@almend.ai before you start; we'll tell you how we read your case. If a product of yours doesn't compete today and we later release something that competes with it, the licence lets you keep using the versions published before that for your product, but not later versions.

## Contributing

Contributions to either folder are licensed to the publisher under the Apache License 2.0, with your commits signed off, so the publisher can publish them under the folder's licence. See [CONTRIBUTING.md](../CONTRIBUTING.md).

## Questions

Write to the address in the [legal notice](legal/impressum.md).
