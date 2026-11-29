# Linux packaging: the sandbox launcher's AppArmor profile

ADR-0021 Amendment B, Option 1. Ubuntu 23.10 and later give a program no rights inside a
user namespace it creates, unless its AppArmor profile allows `userns`. The sandbox
launcher needs one for a tool server's network namespace (Amendment A3), so the .deb
ships a profile for the launcher only.

| File | Installed as |
|---|---|
| `apparmor/usr.bin.dn-sandbox-launch` | `/usr/share/almend/apparmor/usr.bin.dn-sandbox-launch` |
| `deb/postinst` | the package's `postinst` |
| `deb/postrm` | the package's `postrm` |

The launcher itself must be installed as `/usr/bin/dn-sandbox-launch`: the profile attaches
by that path, and a copy anywhere else stays restricted.

## Why the profile isn't shipped straight into `/etc/apparmor.d`
Only AppArmor 4 (`abi/4.0`) knows the `userns` rule. AppArmor 3 (Ubuntu 22.04, Debian 12)
can't parse the profile, and a file it can't parse in `/etc/apparmor.d` fails at every
boot-time load. Those systems don't restrict user namespaces, so they don't need it.
`postinst configure` copies the profile into `/etc/apparmor.d` and loads it
(`apparmor_parser -r`) only where `/etc/apparmor.d/abi/4.0` exists. On remove or purge,
`postrm` unloads it and deletes it with its cache. On upgrade it's left in place, and the
new `postinst` reloads it. A profile that doesn't load is reported on stderr. The package
still installs, and the app reports the cause on the server's row.

## Wiring it into the Tauri bundle
In `apps/desktop/tauri.conf.json`, under `bundle.linux.deb`:

```json
"files": {
  "/usr/share/almend/apparmor/usr.bin.dn-sandbox-launch": "../../packaging/linux/apparmor/usr.bin.dn-sandbox-launch"
},
"postInstallScript": "../../packaging/linux/deb/postinst",
"postRemoveScript": "../../packaging/linux/deb/postrm"
```

## What the profile doesn't cover
A program the launcher execs inherits the profile, so it could create user namespaces as
well. The launcher's seccomp filter is what takes that away from a server before it starts.
It denies new namespaces through `clone`/`unshare` with `CLONE_NEW*`, and through `setns`
and `clone3`. The self-test must check that a server can't create one.

## Checked on (spike, 2026-11-29)
| System | AppArmor | Restricts userns | `postinst` |
|---|---|---|---|
| Ubuntu 24.04.5, kernel 6.8 | 4.0.1 | yes | installs and loads; launcher gets a namespace with loopback; `postrm remove` restores the restriction |
| Debian 12, kernel 6.1 | 3.0.8 | no | skips (the profile can't be parsed there) |
| Ubuntu 22.04.5, kernel 5.15 | 3.0.4 | no | skips (the profile can't be parsed there) |

| Ubuntu 22.04.5, HWE kernel 6.8 | 3.0.4 | no (`apparmor_restrict_unprivileged_userns` is 0) | skips |
| Debian 12, backports kernel 6.12 | 3.0.8 | no | skips |

The table covers the profile only. On their stock kernels, Debian 12 (Landlock ABI 2) and
Ubuntu 22.04 (ABI 1) are below the sandbox's Landlock ABI 3, so the sandbox itself is
unavailable there and says so (ADR-0021 §2). With Ubuntu's HWE kernel (ABI 4) or Debian's
backports kernel (ABI 6) it works: `dn-sandbox`'s e2e tests pass. They also pass on stock
Ubuntu 24.04 (ABI 4).
