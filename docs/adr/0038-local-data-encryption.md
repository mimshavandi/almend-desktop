# ADR-0038: Encrypting Almend's own local data: what it would protect against, and what we would build

**Status:** Accepted (owner, 2026-12-20; the decisions are in §7). No code changes with this document. · **Date:** 2026-12-20 · **Deciders:** project owner, lead · **Relates to:** [ADR-0007](0007-local-storage-and-secrets.md) (local storage and secrets), [ADR-0009](0009-security-baseline.md), [ADR-0013](0013-plugin-api.md) (add-on databases), [ADR-0014](0014-demios-node.md) §7 (secrets on a Node), [ADR-0022](0022-data-origin-and-retention.md), [ADR-0025](0025-node-is-a-role.md), [ADR-0027](0027-storage-housekeeping-and-retention-limits.md) (what is stored), [ADR-0035](0035-shared-spaces.md), `docs/design/dn-sync.md` §9.5

The owner asked whether Almend should encrypt its own data on the computer, "if it makes us safer". This ADR answers that question first, then lists what could be built, what each choice protects and what it doesn't, and what it would cost. It adds no dependency. The ones each option would need are listed for the owner to decide.

## The short answer

**Yes, a little, and only against some threats. It is not a replacement for disk encryption.**

- **It helps** when a copy of Almend's data folder leaves the computer without the system keychain next to it: a backup tool that copies the folder, a cloud folder the person moved the data into, a disk image sent for repair or support. It also helps when a laptop without disk encryption is stolen, but only as much as the login password protects the keychain. And it gives **Delete all** a stronger meaning on solid-state disks: destroying the key makes the data unreadable even where old blocks stay on the disk.
- **It doesn't help** against malware or another program running as the same person (it can usually ask the keychain for the key, or read Almend's memory), against a computer that is unlocked, asleep or running when it is taken, or against someone who knows the login password.
- **A stolen laptop with FileVault, BitLocker or LUKS turned on** is already protected by the system. Our own encryption adds almost nothing there.
- **It has a cost the person can feel:** if the key is lost, the data can't be read. That needs a recovery plan before anything is built.

**Recommendation (details in §6):** tell people to turn on disk encryption first, because that is the largest real protection. Then encrypt the main database with SQLCipher and a random key in the system keychain, the same way add-on databases already work. Don't build a passphrase mode, Secure Enclave or TPM binding, or file-by-file encryption now. Leave the Node as it is.

## 1. Context: what is stored, and where

Sources: the code on `main`, ADR-0027 §1, `docs/user/privacy.md` and `docs/user/node.md`. Things I could not confirm from the code are in §8.

### 1.1 On the person's computer

The data folder is `~/Library/Application Support/<app id>` on a Mac, `%LOCALAPPDATA%\<app id>` on Windows (the local folder, not the roaming one), and `$XDG_DATA_HOME/<app id>` or `~/.local/share/<app id>` on Linux. `ALMEND_DATA_DIR` overrides it.

| What | Where | Protected today |
|---|---|---|
| **The main database** (`almend.sqlite3`, plus its `-wal` and `-shm` files): chats and messages, summaries, projects and their instructions, **memory**, **artifacts** and every version, artifact storage, the **search index** (the text of indexed files and chats, and their embeddings), the tool ledger and full tool results, the activity list, run records, background jobs and held approvals, the sync log, and the synced copy of shared spaces | the data folder | A plain SQLite file. Deleted text is overwritten (`secure_delete`). Nothing else. |
| **Files** the person adds to a project or attaches to a chat (copies) | the data folder | Plain files. On Linux and macOS a project's folder is `0700` and its files `0600`. On Windows they inherit the folder's permissions. (I didn't check the database file's own mode.) |
| **Add-on databases**, one per add-on | the data folder | **Encrypted** with SQLCipher. Each has its own random 256-bit key in the keychain (`device/addon-db.<id>`). A file whose key is missing is an error; a new key is never made in its place. |
| **Models and speech models** | the models folder | Public weights. Not secret. (An adapter trained on a person's own data would be: none is made today.) |
| **Logs** | nowhere | Standard error only, nothing is kept, and a model-run line holds counts and timings, never content (ADR-0027 §1.4). A future log file is bound by ADR-0022 §5. |
| **Exports** the person asks for (for example the memory export) | where they choose | `0600` on Linux and macOS. It is their file once written. |
| **Secrets** | the system keychain (`keyring`: macOS Keychain, Windows Credential Manager, Linux Secret Service) | provider keys, tool-server tokens, this device's identity and group keys, a Node's records keys, add-on database keys, the licence. Never in the database or in logs. |
| **The phone app** | one small database | iOS "complete file protection", keys in the Keychain. It holds no chats. |

### 1.2 On a Node

A Node runs the same engine and keeps the same kind of folder. Two things are different:

- **Its records are already sealed.** The synced chats, projects and messages it keeps for new devices are stored encrypted (AES-256-GCM) under a **records key** in its secret store, so a copy of the database without that key doesn't show their content (`dn-sync` §9.5). What stays readable: record ids, which message belongs to which chat, sizes, times, and the device list.
- **Its secret store is chosen by the person who runs it:** the system keychain, an encrypted file keyed from a systemd credential (which can be sealed to a TPM), a container secret, or a key file on another disk. `insecure-plaintext` exists for tests and every client marks it **Unprotected**.
- ADR-0014 §7 says "the database is encrypted at rest with SQLCipher". **That is not what was built.** The records are sealed; the rest of the database is a plain SQLite file. This ADR doesn't rewrite that sentence (accepted ADRs are superseded, not edited), and §6 proposes how to settle it.

### 1.3 What already exists that we can reuse

- SQLCipher and a vendored OpenSSL are **already built into every Almend binary**. `dn-addons` turns on `rusqlite`'s `bundled-sqlcipher-vendored-openssl`, and Cargo builds one SQLite for the whole program, so every database we open already links SQLCipher. Databases opened without a key stay plain files. The owner approved this on 2026-12-02 "for add-on databases only" (`docs/dependencies.md`), so using it for the main database is a change of scope for the owner to confirm.
- A key-in-the-keychain pattern with the right failure rules (`dn-addons`): make the key only when there is no file, never replace a missing key.
- AES-256-GCM through `aws-lc-rs`, already used for the Node's records (`dn-sync`).
- `secure_delete`, `VACUUM` after **Delete all**, and the rule that a purged chat must not be recoverable from the file (T-STORE-11).

## 2. Threat model

For each threat: what the attacker gets, what protects the data today, and what our own encryption would add. "Key in the keychain" means a random key kept the way add-on database keys are.

| Threat | What they get | Today | What our encryption adds |
|---|---|---|---|
| **A. Lost or stolen laptop, disk encryption on** (FileVault, BitLocker, LUKS), computer off or locked | Nothing readable | The system's disk encryption | **Almost nothing.** The system already protects every file, including swap and hibernation files, which ours can't. |
| **B. Lost or stolen laptop, no disk encryption** | Every file on the disk, including the data folder, and the keychain file | Only file permissions, which a person with the disk ignores | **A key in the keychain** makes the attacker also get past the keychain, which is locked by the login password. That is as strong as the password: a short password, a computer that logs in on its own (common on Linux), or a keychain with an empty password gives no protection. **A passphrase we ask for** is as strong as the passphrase. |
| **C. Other programs or malware running as the same person** | Everything the person can read, while they are logged in | Nothing. On a Mac another program asking for the keychain item gets a prompt, but the person can click through, and malware can often avoid it. Windows Credential Manager and Linux Secret Service give a program of the same user no real barrier. | **Very little** with a key in the keychain: the malware reads the key as well. A passphrase doesn't help once Almend is open, because the key is then in its memory. A **sandboxed build** (a store build) puts the data in a folder other programs can't read, which helps more than any of our own options. |
| **D. Backups and cloud copies of the data folder** (Time Machine, iCloud Drive, OneDrive, Backblaze, a copied folder) | The database and the files, in whatever form we wrote them | Nothing. By default the data folder is not in iCloud Drive or OneDrive's synced folders (Library on a Mac, the local app data folder on Windows), but backup tools copy it, and a person who sets `ALMEND_DATA_DIR` to a synced folder puts it there. A Time Machine backup is only encrypted if the person turned that on. | **Helps** when the copy doesn't include the keychain: a tool that copies only the data folder, a cloud folder, a copy sent for support. **Helps less** when the tool copies the whole home folder, because it takes the keychain file too (still locked by the login password, as in B). |
| **E. A forensic copy of the disk** | As in B | As in B | As in B. |
| **F. A forensic copy of a running or sleeping computer** (memory, hibernation file, swap) | The keys and the decrypted data | Nothing | **Nothing.** The key is in memory while Almend is open. Only disk encryption covers hibernation and swap. |
| **G. Deleting data for good** | The old blocks of a deleted chat on a solid-state disk, which can keep them after we overwrite them | `secure_delete`, then `VACUUM` on Delete all, which don't reach worn-out or remapped blocks | **Helps.** If the database is encrypted, destroying the key makes every old block unreadable at once. |
| **H. The Node's data folder** | As in B, D and E, for a machine we don't control | Records sealed under the records key. The rest is a plain database. The secret store options of ADR-0014 §7 | **Small.** The content is already sealed. Encrypting the whole file would also hide the structure (ids, sizes, times, which message is in which chat, the device list). The records key and any new key sit in the same secret store, so someone who has both the disk and the store gets everything either way. |
| **I. A person with the login password, or an administrator** | Everything | Nothing, by design | **Nothing.** |

What this adds up to: our own encryption is useful against **copies of the data that travel without the keychain** and against a **stolen computer with a strong login password and no disk encryption**. It does almost nothing in the cases where someone is already inside the person's session, and it duplicates disk encryption where that is on.

## 3. What would be encrypted

Nearly everything we hold about a person is in one place: the main database. Encrypting that file covers chats, messages, memory, artifacts and their versions, the search index (which holds the text of indexed files twice, and embeddings that can leak content), the tool ledger and full tool results, the activity list and the synced copy of shared spaces. SQLCipher also encrypts the write-ahead log, which a plain-file approach would leave out.

| Store | In scope? | How |
|---|---|---|
| Main database and its write-ahead log | **Yes** | SQLCipher, one key |
| Add-on databases | Already | Unchanged |
| Files added to projects and chats | **Later, if at all** | They are copies of files the person has elsewhere, in the clear. Encrypting them would protect little that isn't already exposed at the original. If we do it, AES-256-GCM with a key derived from the database key for each file, using `aws-lc-rs`. |
| Artifacts | **Yes**, they are in the database | |
| Memory | **Yes**, it is in the database. A memory export is a file the person asked for, so it stays theirs. | |
| Logs | **Nothing to encrypt:** none are kept. A future log file holds no content (ADR-0022 §5), so it needs no key. | |
| Secrets | **Already** in the keychain | |
| Models | **No.** Public weights. | |
| SQLite's temporary files | **Set `temp_store` to memory** for the main database. A plain temporary file written during a big sort could hold content outside the encrypted file. The add-on database code already notes that temporary data isn't encrypted. | |

## 4. Options

Each option lists what it protects against, what it doesn't, the cost, how existing data moves, how a lost key is handled, and the dependencies. "Same-user malware" means threat C.

### A. Do nothing in the app; tell people to turn on disk encryption

- **Protects:** nothing new. It points at the protection that covers A, B, E and part of F.
- **Doesn't:** D and G.
- **Cost:** a documentation page and a line in Settings that says whether disk encryption is on, where the system will tell us (macOS can; Windows needs more rights; Linux has no single answer). It informs and never blocks.
- **Migration / recovery / dependencies:** none.

### B. SQLCipher for the main database, a random key in the keychain

- **Protects:** B (to the strength of the login password), D when the keychain isn't copied, E the same, G. 
- **Doesn't:** C, F, I. A person without a working keychain gets no protection (see failure below).
- **Performance:** every page is encrypted and checked as it is written and read. The cost is expected to be small next to the model and the network, but I haven't measured it. The first step of the work measures it on a real, large database, including the search index. With a random key there is no slow key stretching at open; only a passphrase needs it.
- **Migration:** a one-time copy of the whole database into a new encrypted file (`sqlcipher_export`), then an integrity check and a count of rows per table, then the old file is replaced. The old file stays until the new one is checked, so a crash at any point leaves a working database. Needs room for a second copy. Shows progress for a big database. A plain file overwritten on a solid-state disk may still leave blocks behind: say so in the docs, and note that disk encryption is what covers old blocks. The paired Node and any other device are unaffected: they sync records, not the file.
- **When the keychain isn't there** (Linux without a Secret Service, a locked keychain at start, a keychain the person reset): the app **doesn't open the database and says why**, and never makes a new key in place of a missing one (the rule already used for add-on databases). The project's rule on reduced modes applies (allowed only if useful and labelled in the app): where there is no usable keychain on first start, the app says so and keeps the database as it is, labelled **Not encrypted** in Settings, until the keychain works. That is a labelled mode, not a quiet fallback.
- **Recovery if the key is lost:** the key is lost when the keychain entry is deleted, the computer is replaced and only the data folder is restored, or the keychain is reset. **The data can't be read.** Mitigations, which the owner should choose among: (1) a **recovery key** shown once when encryption turns on, to write down, like the recovery code of ADR-0025 §4.7; (2) for a paired person, chats and projects sync back from the Node after a fresh start, while memory, artifacts, settings and files don't (`docs/user/node.md`, "What syncs"). I recommend (1) and (2) together.
- **Dependencies:** **none new.** `rusqlite` with `bundled-sqlcipher-vendored-openssl` is already built in. What changes is the scope of the 2026-12-02 approval, and every place that opens the database (`dn_store::open`, `open_connection`, and the `dn` command line, which links `dn-store`) must set the key. The `dn` Node binary needs a decision too (§5).
- **Effort:** medium. The opening code is small. The migration, the recovery key screen and the "no keychain" state are most of the work.

### C. Encrypt files one by one with a key in the keychain

- **Protects:** the same threats as B, for files. 
- **Why not for the database:** SQLite needs random access to pages. Encrypting the file as a whole means decrypting it to memory or to a temporary file while it is open, which brings back the leak this is meant to prevent, and makes every write expensive. SQLCipher already does this per page, correctly.
- **For files added to projects:** possible with AES-256-GCM through `aws-lc-rs` (already used for the Node's records), a random per-file key wrapped by a key derived from the database key. **No new dependency.** Low value (see §3), so it follows B only if wanted.

### D. An optional passphrase

- **Protects:** B, D, E more strongly: the key isn't on the disk or in the keychain, so a copy of the data folder and the keychain still can't be opened without the passphrase. 
- **Doesn't:** C (the key is in memory while the app is open), F, I.
- **Cost:** the person types it at every start. **No background jobs, no scheduled runs, and no Node role on that computer while it is locked.** A forgotten passphrase loses the data unless a recovery key exists. A weak passphrase gives weak protection however strong the cipher is.
- **Migration:** as B, with the key derived from the passphrase.
- **Dependencies:** SQLCipher can derive a key from a passphrase itself (PBKDF2) with **no new dependency**, but that is weaker against graphics cards than Argon2. **Argon2id would be a new crate (`argon2`)**, the owner's call. It isn't in the tree now (`Cargo.lock` has no `argon2`, `scrypt` or `pbkdf2`).
- **Recommendation:** not now. Offer it later, as an opt-in on top of B, if people ask.

### E. Bind the key to the hardware: Secure Enclave, TPM

- **Protects:** B and E more strongly: the key can't be copied off the computer, so a disk image or a stolen disk moved to another computer can't be opened even with the login password. On a Mac, a key in the Secure Enclave that only our signed app may use also makes **same-user malware** (C) much harder, which no other option does well.
- **Doesn't:** F, I, and not a malware that is running inside our own process.
- **Cost:** three platforms, three implementations: Secure Enclave on macOS (needs a signed build with the right entitlement, and doesn't work in an unsigned development build), TPM through CNG on Windows, a TPM through `systemd-creds` or TPM2 tools on Linux, where support varies by machine. A new motherboard, a reinstall or a restore on a new computer makes the key **permanently unreadable**, so a recovery key becomes mandatory. A backup can't be restored to another computer by design.
- **Dependencies:** on macOS, `security-framework` is already in the tree through `keyring`, but Secure Enclave keys need more of its API and probably a small amount of platform code. On Windows, the `windows` crate (present transitively; a direct use is a dependency decision). On Linux there is no common crate.
- **Recommendation:** not now. Revisit when the macOS and Windows builds are signed and shipped and the recovery key exists, and then macOS first.

### F. Encrypt individual records or columns in the database

- **Protects:** the same as B, for the columns chosen.
- **Why not:** it breaks the search index and any query on those columns, adds a key-management step to every read and write, and doesn't cover the index, the ledger or the sync log, where the same text lives. SQLCipher gets the same effect for the whole file without touching a query.

### G. Ask the operating system to encrypt our folder

- Windows EFS (not on every Windows edition), Linux `fscrypt` (needs setup by an administrator), nothing equivalent for a folder on macOS. Behaviour differs by platform and the person must set it up, which is what option A already asks of them with a better tool. **Not recommended.**

### Comparison

| | Protects against | Not against | New dependency | Needs recovery key | Effort |
|---|---|---|---|---|---|
| **A.** Disk encryption advice | A, B, E, part of F (the system's own) | D, G | none | no | low |
| **B.** SQLCipher + keychain key | B (login password), D, E, G | C, F, I | none (scope of an approval changes) | yes, strongly advised | medium |
| **C.** File by file | as B, for files | C, F, I | none | yes | medium |
| **D.** + passphrase | B, D, E strongly | C, F, I | none (PBKDF2) or `argon2` | yes | medium on top of B |
| **E.** + hardware | B, D, E strongly; C on a signed Mac | F, I | per platform | mandatory | high |
| **F.** Per column | as B, partly | search, index, log | none | yes | high, and breaks features |
| **G.** OS folder encryption | varies | varies | none | no | low, but uneven |

## 5. The Node

- The Node's content is already sealed, and the machine's owner chooses the secret store. An encrypted whole-file database would hide the structure, but the key is in the same secret store as the records key, so it adds little against the threats a Node faces (ADR-0014 §7: someone with the disk but not the store).
- **ADR-0014 §7's sentence about SQLCipher doesn't match what was built.** Settled one of two ways; the owner chose the first (§7, question 6): (1) a short amendment to ADR-0014 saying that the Node seals its records and that whole-file encryption follows only if option B proves out on the desktop; (2) build whole-file encryption for the Node too, with the key in the Node's secret store, using the same code as the desktop.
- Whatever is decided, the Node docs keep recommending full-disk encryption on its machine, as they do.

## 6. Recommendation

1. **Do option A now.** Write a short page ("Turn on disk encryption") and add a line to Settings that says whether the computer's disk is encrypted, where the system can say. It never blocks. This covers the largest real risk (a lost laptop) at the lowest cost, and every other option assumes it.
2. **Build option B**, in this order, each step reviewed on its own:
   1. A measurement on the maintainer's real database: open time, read and write speed, size, the search index.
   2. The key and the open path, a recovery key shown once, and the "no keychain" state, labelled in Settings.
   3. The one-time migration with the checks described in §4. Existing data is migrated with a clear message, and new installs start encrypted. **Delete all** destroys the key as well as the data.
   4. Set `temp_store` to memory for the main database.
3. **Don't build** D, E, F or G now. Revisit D (passphrase) on demand and E (hardware) after signed builds and the recovery key exist.
4. **Leave project and chat file copies** as they are, and name them in the docs as not covered, until there is a reason to do C.
5. **The Node:** amend ADR-0014 §7 as in §5, option 1.
6. **Never promise more than this ADR says.** The words in the app and docs are "protects a copy of your data folder and a computer that is stolen without disk encryption. It doesn't protect against a program running as you, or against a computer that is on and unlocked." No "military grade", no "fully encrypted".

## 7. Decisions (owner, 2026-12-20)

The six questions, each with the owner's answer. All six went the way §6 recommends.

1. **Scope of SQLCipher.** *Question:* the 2026-12-02 approval says "for add-on databases only"; extend it to the main database? **Decision: yes.** The approval is extended to the main database. No new package; `docs/dependencies.md` records the wider scope.
2. **Default.** *Question:* encrypted from the first start with automatic migration, or an opt-in switch? **Decision: encrypted from the first start.** New installs start encrypted. Existing data is migrated automatically, with a clear message, and a backup of the plain database is kept until the migration has succeeded and been checked (§4).
3. **Recovery.** *Question:* a recovery key, a paired Node, or both? **Decision: both.** A recovery key is shown once, and a paired Node holds a copy of the data.
4. **Computers without a usable keychain.** *Question:* stay plain and labelled, or refuse to start? **Decision: stay plain, labelled "Not encrypted"** in Settings. No silent fallback: the label is always shown while the database is plain.
5. **A passphrase later.** **Decision: decided later.** Nothing is built for it now, and no key-stretching choice is made.
6. **The Node.** *Question:* amend ADR-0014 §7 only, or encrypt the Node's database too? **Decision: amend ADR-0014 §7 to match what was built** (done with this ADR, §5), and encrypting the Node's database is its own task (#1308).

## 8. What I haven't checked

- **How each platform's keychain behaves toward other programs and offline copies.** Whether another unsigned program gets a prompt on a Mac, how Windows Credential Manager and Linux Secret Service behave when the login password is short or the computer logs in on its own, and how much a login password protects a copied keychain file. The table in §2 describes the usual behaviour and should be tested on each system before any claim goes in the product or the docs.
- **What a stolen Mac without FileVault exposes**, with its internal storage (always encrypted by the hardware, but unlocked at start when FileVault is off).
- **Whether SQLite's temporary files are written for the main database** in normal use, and how often.
- ~~**The cost of SQLCipher on our database**, and whether the search index's full-text tables behave the same under SQLCipher.~~ Measured: §9.2.
- **Whether a store build's sandbox applies** to Almend's folder on each store.
- **That the default data folder is outside iCloud Drive and OneDrive's synced folders**, as the folder locations suggest (Library on a Mac, the local app data folder on Windows), and which backup tools copy it.
- **That `secure_delete` plus `VACUUM` is all we do** to remove deleted content (I read the store code and ADR-0027, not every writer).

## 9. Implementation notes

### 9.1 The key hierarchy (lead, 2026-12-20; built in the key step)

Option B said "a random key in the keychain". What is built keeps a layer between the two, so a lost or replaced key never means encrypting the database again:

- A random 256-bit **data key** encrypts the database (SQLCipher, as a raw key, so there is no key stretching).
- The data key is stored only **wrapped**, in `almend.keys` beside the database, as a list of wrappings of the same data key. Each is AES-256-GCM with a fresh random nonce and associated data that binds it to its purpose, the file's version, its state (`creating` or `ready`), the password-store entry and the database's id (all length-prefixed), so a wrapping made for one purpose, entry or database doesn't open as another, and a wrapped key copied into another database's keys file doesn't open. The AEAD is the one already in the tree (`aws-lc-rs`); no new crate.
- **Wrapping 1, the keychain key:** a random 256-bit key kept in the system's password store as `device/main-db.<id>`. The id is random, made with the database and written in `almend.keys`, so every data folder has a key of its own: a second folder (`ALMEND_DATA_DIR`, a restored copy) can't replace the key of the first, which one shared entry would allow. This is what opens the database at every start.
- **Wrapping 2, the recovery key (a later step):** 13 groups of four symbols chosen at random (52 symbols of 5 bits, 260 bits of secret) and a 14th group that is a check, shown to the person once. The wrapping key is made from the 52 symbols with HKDF-SHA256, salted with the database's id, so nothing is stored for it but the wrapped data key itself. A password-hashing function (Argon2) isn't needed, because the secret is random, not chosen by a person, so there is nothing to guess. A new recovery key is a new secret and a new wrapping; the old one stops working for the current `almend.keys` (an older copy of the file still opens with the old key, and Settings says so), and the data is not touched. A leaked recovery key is replaced the same way, but a copy of the keys file made before still opens with it, so a key that was exposed needs the data key itself replaced, which making a new key does not do.
- **Wrapping 3, a paired Node (later):** one more wrapping of the same data key. A new keychain entry (a reinstall, a new account, a restored backup) is a new wrapping of the data key, made after the data key was opened with the recovery key or the Node's.
- At start, by what is at the database's path: **nothing** (a new install) makes both keys and creates the database encrypted, but only if there is no `almend.keys` either: keys whose database isn't there (a drive that isn't connected, a restore, a file moved aside) are the only way back to it, so they are never replaced, and the app says the database is missing instead (the recovery screen is a later step). One exception: `almend.keys` says `state: creating` until the new database was opened and migrated for the first time, then `ready` (rewritten atomically, a hard error if that fails, and done on a later start if the first one didn't get that far). Keys that say `creating` with no database belong to a first start that was cut short, when no data existed yet: the write-ahead files, the password-store entry (only if it opens that file's own wrapping, so an edited or copied file can't delete another database's key; the state is part of what the wrapping is bound to, and flipping to `ready` seals the wrapping again, so a `ready` file edited to say `creating` no longer opens and can't pass for an unfinished start) and then the keys file are removed (the keys file is put aside as `almend.keys.discarded`, or `.discarded.1`, `.discarded.2` … if keys are already put aside there, never replacing them, and not deleted, so the one thing a recovery key opens is never destroyed by a start), in that order, the keys file being the point of no return, and the start is fresh. `ready`, no state, or a file that can't be read stays "database missing". The key is read back from the password store before anything is encrypted, and a store that can't keep it, or says no, gives a plain database with its own reason ("couldn't keep a key" or "was refused"), so Try again can encrypt it later; a **plain** database opens as it was (until the one-time migration); an **encrypted** database opens only with its keys. If the password store has no key, the file is missing or damaged, or the key doesn't open it, the app does not start and says the key is missing. It never creates an empty database in its place, and it never opens the encrypted file another way. A computer whose password store can't keep a key gets a plain database, labelled **Not encrypted** with the reason.
- **What isn't wiped.** The key is wiped from the buffers this code owns (`Zeroizing`; the `PRAGMA key` text is built in one buffer sized so it never grows). SQLCipher and SQLite keep their own copies while a connection is open: the `CString` the statement text becomes, the prepared statement, and SQLCipher's key schedule. We can't wipe those from Rust. They live in the app's memory only as long as the connection, which is the same exposure as the data key itself, and a program that can read this process's memory is outside what this protects against (§2).
- **The one-time migration** of a plain database (an install from before encryption), at start, when the password store works:
  1. keys are made and `almend.keys` is written with `state: migrating` (the plain database is the one that holds the data until the switch);
  2. `sqlcipher_export` copies the plain database into `almend.sqlite3.encrypting` with the same cipher settings as any other database here, and the copy is checked: the same schema, the same number of rows in every table and a checksum of what each table holds, a clean integrity check, and the same answer to a search of each full-text table. Before it starts, the migration checks that the folder's disk has about twice the database's size free, and if it hasn't, the database opens plain with that reason;
  3. what is left of the plain database's write-ahead log is removed, the plain file is renamed `almend.sqlite3.plain-backup`, the checked copy is renamed to `almend.sqlite3` (the folder is synced after each), the encrypted database is opened and the keys say `ready`;
  4. the backup is kept until a recovery key has been saved or seven days have passed since the migration began, whichever is first, and is then, at a start that opens the encrypted database with keys already `ready`, overwritten with zeros and deleted. The time the migration began is stored in `almend.keys` and bound into the wrapping (it is part of the associated data), so the file can't be edited to make the copy due early; a clock set back only keeps it longer. Settings says while the copy exists: "A copy from before encryption is still in your data folder. Almend deletes it once you've saved a recovery key, or after 7 days." This is **not a secure erase and nothing says it is**: on an SSD, a copy-on-write filesystem (APFS, Btrfs, ReFS), or where there are snapshots or backups of the data folder, the old blocks and old copies of the plain database can stay. Disk encryption (FileVault, BitLocker, LUKS) is what protects those; step 9's page on encryption says so in the same words. The rule for when the backup goes is one function (`backup_is_due`), so it can change without touching the rest.

  A failure before step 3 leaves the plain database exactly as it was, and so does a folder that can't be listed for keys (it opens plain, with the reason); the database opens plain, labelled "Not encrypted" with the reason, and the next start tries again. A power cut at any point leaves one good database: before the first rename, the plain one (keys `migrating` are replaced by a fresh attempt); between the two renames, a start that finds no database, the backup, the checked copy and `migrating` keys finishes the second rename; after them, the encrypted one opens and flips `ready`. A plain database next to keys that don't say `migrating` (a restored old copy, one put there by hand) is refused and left alone, because opening it would start a second history beside the encrypted one (#1324); the message names the file and says to move it out of the data folder. `migrating` is believed only if the keys open with the password store's key (the state is part of what they are bound to): a file edited to say `migrating` moves, renames and deletes nothing, and keys for an entry that opens something else are never deleted. This protects against accidents (a restored copy, a half-finished start), not against someone who can write the data folder: they can put a plain database there as it is, and the keys file beside it only decides which start it gets.
- **The window opens before the database** (so the wait of the migration, and a start that can't finish, can be shown). The database opens on a thread of its own; the app's window is created at once if the migration begins or the open fails, and otherwise when the database is open. The page shows nothing until the start says it is ready: "Encrypting your data" while the migration runs, then the app with a toast; or, if the start can't finish, "Almend can't open your data" with **Try again** (the app restarts, which runs the start again) and **Copy details**. A migration that failed, or a computer with no usable password store, opens the app on the plain database with a message at the top. A window opened early is placed without the saved position for that one start. A panic on the start thread, or on the main thread while the start finishes, is a failed start like any other: the window opens and says so. A start that fails after the database opened (the window or the menu) says that it did ("Almend opened your data but couldn't finish starting."), and what can fail comes before anything that keeps running on its own (add-on jobs, sync, indexing), so a failed start leaves nothing running behind it. "Try again" is the app starting again through its normal exit, and the command only works from a failed start or from the "couldn't encrypt" notice. A window opened early is put where it was when the database is open. Copy details writes the home folder as `~`; the details still hold the data folder's path under it and the reason in the system's words, and leave the computer only when the person copies them. A link to `almend://` that arrives while the database is opening is kept only if it is the latest one (the deep-link plugin keeps the last), and is read when the start finishes.
- **The recovery key** is 13 groups of four symbols chosen at random (52 symbols of 5 bits, from digits and capital letters without `0 1 I O`) and a 14th group that is a check (20 bits of a SHA-256 of the others), so a mistyped key is told from a wrong one. A wrapping key is derived with HKDF-SHA-256 (salt: the database's id) and wraps the data key a second time, stored in `almend.keys` beside the keychain wrapping with the time it was made; the key itself is never stored. It is made for the person to save and is held in memory only until **I saved it** stores what it opens (the old one stops working then) or it is discarded (**Not now**, Esc, closing). It is offered once by itself after the first encrypted start or the migration (a flag in the keys file), and any time from the Recovery key row in Settings › General › Stored on this computer. Saving a recovery key also deletes the plain copy from before encryption at once (the retention rule in the migration, step 4), and keys that carry a recovery wrapping are never discarded by a start. Every write of `almend.keys` takes one lock, and an edit that reads the file and writes it back holds that lock across both (the write takes the guard as an argument, so this is enforced by the compiler). A key that is forgotten is forgotten by the number of its making, so a late "Not now" can't wipe the key of a later opening. Settings shows "Your chats and settings: Encrypted / Not encrypted" with Try again, and says while the plain copy exists: "A copy from before encryption is still in your data folder. Almend deletes it once you've saved a recovery key, or after 7 days." (an addition to the approved design, decided by the owner). Only the recovery wrapping is replaced; the data is never re-encrypted. Handling of the key's text: it is shown once, held in memory until stored or discarded (numbered per making, so what is stored is what is on the screen, and a dialog that closes before its key arrives discards it), and the page's copy and the string that crosses between the app and the page can't be wiped; the key is never logged. **Copy** puts it on the clipboard and the page empties the clipboard after 60 seconds and when the dialog closes, but only if the clipboard still holds the key and only where the webview lets the page read the clipboard; clipboard history managers and a paste into another app are outside what Almend can undo. **Save as a file…** writes where the person chooses, through a new file renamed over the target (a symbolic link there is replaced, not followed), readable by its owner only on macOS and Linux; on Windows no access list is set, so the file has the folder's, and a synced folder (OneDrive, iCloud Drive) copies it off the computer. **Print…** goes to the system's print dialog, and the print spooler may keep a copy of the page until its job is cleared. So a new recovery key stops the old one working for the current `almend.keys`, not for a copy of that file made earlier (a backup, a synced folder): the old key and such a copy still open the data. Making a new key is for a lost or mislaid key; a key that was exposed would need the data key itself replaced, which this does not do.
- **When the key is missing** (the database is encrypted and the password store has no key for it, or the one it has doesn't open it) the start fails into a window of its own, "Almend can't open your data", not the generic failure: nothing is opened, created or changed. **Open my data** takes the recovery key (spaces, dashes and case don't matter). A key of the wrong shape or check is told from one that doesn't open this data (or when no recovery key was ever made for it). A key that opens the data key is also checked against the database; then a new random keychain key is stored in the password store under the entry the keys file names (read back before it is used), the data key is wrapped by it again, and the app starts again (the command restarts it itself, and from then on neither action runs again, so Start with an empty Almend can't follow it). Keys whose state isn't `ready` answer "doesn't open this data" like a wrong key, on purpose: a recovery key never opens data whose start didn't finish. Nothing in the database changes; the typed key keeps working, and the next start offers the dialog for a new one, once (`recovery_retyped` in the keys file, cleared when it is offered or another key is made). **Restore from a paired Node** opens the "Lost or broken computer?" help. **Start with an empty Almend** moves the database, its log files, the plain copy from before encryption if it is still there (so a recovery key saved in the new install can never delete it), a half-made encrypted copy, keys put aside earlier and `almend.keys` aside as `<name>.set-aside-<time>` (nothing is overwritten or deleted; a move that fails puts back those already moved, and a marker file (the time and a line end, written and synced under another name and then renamed, so it is either absent or whole) written first lets the next start finish a move the process didn't; a recovery key is refused while a marker exists, and Start with an empty Almend finishes an earlier move before it makes its own, before it looks at anything, so a database is never left apart from its log files or its keys) and starts again as a new install, from the command; the keychain entry stays with the moved keys. Deleting the moved-aside copies with **Delete local data** belongs to step 8, with the key. The two commands work only while the window is in this state, and they run before the app has any state: they read the data folder's own path and the system password store. A data folder that can't be read at all (a drive that isn't connected, no permission) is a state of its own with **Try again**; it touches nothing.
- **Delete all local data destroys the key with the data** (an encrypted database; a plain one is deleted as before). After the rows are wiped and the file compacted, the keys of everything older are removed from the password store and everything older is deleted at once: the plain copy from before encryption (overwritten with zeros first), a half-made encrypted copy, discarded keys and anything set aside by "Start with an empty Almend", with their log files. Only keys the keys file proves are its own (the entry opens its wrapping) are removed from the password store, because the keys file isn't signed and could name another database's entry (one that isn't proved, or a file that can't be read as keys, is left and logged); only the files Almend itself makes are deleted, by exact name (never `almend.sqlite3.bak` or anything else that starts alike), and the plain copy is overwritten with zeros only when it is a regular file with no other name that is the one that was checked (on Unix, the same device and inode), a link or a file with a second name being removed itself. The last step runs only when nothing else failed: a marker file (`<database>.delete-pending`) is written first, on a handle that is then synced (a read-only handle can't be flushed on Windows), with the folder; then the key to the live data is removed from the password store, and the app restarts. If the marker can't be written the key is still there and the app goes on; if the key can't be removed the marker is taken away again. A start cut short between the two finds the marker and finishes the job. The next start deletes the live database and `almend.keys`, with the entry once more, before it looks at anything, then what older data is left (a failure there is logged and doesn't stop the start, because those copies' keys are gone), makes the removals reach the disk, and removes the marker last, so a start cut short is finished by the next one. Only regular files and links with the right names are older data (a folder with such a name is left alone), and a folder that can't be listed is a failure, not an empty answer. The restart has no result to check: the app exits at once, and the page keeps its dialog busy, so nothing is written meanwhile. The dialog says "Almend restarts to finish deleting." for an encrypted database only. It is then a new install with a new key. If anything fails before that step, the person is told ("Try again") and no marker exists, so a start never deletes data they went on using. The recovery key opens nothing afterwards: the wrapping it opened is deleted with the keys file. Copies of the old file that Almend didn't make (a backup tool's, a snapshot) stay unreadable because their key is gone, which is the point; deleting a file's bytes from an SSD is not claimed.
- The data key is not kept in the app's memory beyond the connections that use it. Recovery and Node wrappings read it again by unwrapping with the keychain key.

### 9.2 What SQLCipher costs here (measured, 2026-12-20)

`apps/desktop/src/db_measure.rs` builds a database with the app's own migrations and generated text, encrypts a copy with `sqlcipher_export` (what the one-time migration does) and runs the same work on both, warm. Apple-silicon Mac, release build, SQLCipher 4.20.0, 4 KiB pages, a raw key, WAL; 2,000 chats, 60,000 messages, 3,000 memory items, 40,000 knowledge chunks (171 MiB); milliseconds:

| What | Plain | Encrypted |
|---|---:|---:|
| open and first read | 1.9 | 1.4 |
| 1,000 messages by id | 4.1 | 13.4 |
| read every message once | 44 | 180 |
| 20 memory searches (FTS5) | 3.9 | 4.2 |
| 20 knowledge searches (FTS5) | 82 | 94 |
| 1,000 single-row writes | 89 | 67 |
| 100 writes of 100 rows | 333 | 463 |
| integrity check | 324 | 720 |
| file size (MiB) | 170.8 | 171.7 |

Encrypting the whole database once took 1.0 s (850 MiB: 2.6 s). At five times the size every ratio stayed the same. The slowest ratio is reading every page (about 4x), which no screen does; what a person waits for (opening, listing chats, a chat's messages, searching) is within a few milliseconds of plain. The full-text indexes work under SQLCipher, and the write-ahead log holds no plain text. This answers the "cost of SQLCipher" and "full-text tables" items in §8. Not measured: a cold start from a slow disk, Windows and Linux, a real database.

## Consequences

A copy of the data folder is unreadable without the keychain entry. The person can lose their data by losing the key, so the recovery key and the paired Node's copy matter. Every opener of the main database needs the key. The build keeps SQLCipher and the vendored OpenSSL, which it already carries. A computer with no usable keychain keeps a plain database and says "Not encrypted". The answer to "is my data encrypted?" is "the database, yes, if the keychain works; the disk, if you turned it on".

## Action items

Each is its own issue and its own reviewable change:

- A page "Turn on disk encryption" and a Settings line for it (option A).
- The measurement of SQLCipher on a real database (§6, step 2.1).
- The key in the keychain and the open path for the main database.
- The one-time migration, with the backup kept until it succeeds.
- The recovery key: its screen goes through the Design System first, then the code.
- The "Not encrypted" label in Settings.
- `temp_store` in memory for the main database.
- Encrypting the Node's database (#1308).
