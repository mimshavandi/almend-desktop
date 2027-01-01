# Encrypted data

Almend encrypts its database on this computer. The database holds your chats, projects and their instructions, memory, artifacts, tool history and settings. This page says what that protects, what it doesn't, and what to do if Almend loses its key.

Almend uses the same one-sentence promise everywhere, and nothing stronger:

> Almend encrypts its database on this computer. That protects a copy of your data folder, and a computer that is stolen without disk encryption. It doesn't protect against a program running as you, or against a computer that is on and unlocked.

**Settings › General › Stored on this computer** shows the state of your data, your recovery key and your computer's disk.

## What is encrypted, and what isn't

- **Encrypted:** the main database, with a random key that Almend makes the first time it starts. Add-ons' databases were already encrypted, each with its own key.
- **Not encrypted:** the copies of files you add to a project or attach to a chat, and models you downloaded. They are ordinary files in the data folder. Disk encryption covers them (see below). The log files in the `logs` folder are not encrypted either; they hold no chat content, file contents or keys.
- The key that unlocks it is kept in your system keychain (macOS Keychain, Windows Credential Manager, or the Secret Service on Linux). The database in a copy of the data folder can't be read without that key or your recovery key: a backup tool that copies only that folder, a folder you moved into a cloud drive, a copy you sent for repair or support.

## What it doesn't do

- It doesn't protect against a program running as you, which can usually ask the keychain for the key. It doesn't protect a computer that is on and unlocked, or someone who knows your login password.
- It isn't a replacement for disk encryption. If a computer is stolen with no disk encryption, the keychain is protected only by your login password. [Turn on disk encryption](disk-encryption.md): it is the larger protection, and it covers everything on the disk.
- If your backup tool copies your whole home folder, it copies the keychain too, which is still locked by your login password.
- **It doesn't erase anything from a disk.** On a solid-state drive, on a file system that writes changes to new places (APFS, Btrfs and ReFS), and wherever there are snapshots or backups of your data folder, old blocks and old copies of a file can stay after the file is deleted. Almend can't see them and doesn't claim to remove them. What it does is destroy the key: see [Delete all local data](#delete-all-local-data).

## When you first open Almend after an update

If Almend finds your chats in an unencrypted database, it encrypts them while you wait ("Encrypting your data"), checks the result, and tells you when it is done. A new install starts encrypted when your system keychain works.

If encrypting doesn't work, nothing is lost. Your data stays as it was and Almend opens it unencrypted, with **Not encrypted** and the reason in Settings, and tries again at the next start. The usual reason is that Almend couldn't use your system's password store to keep a key.

### The copy from before encryption

While it encrypts, Almend keeps a copy of your old database next to the new one, in case something goes wrong. Settings says so: "A copy from before encryption is still in your data folder. Almend deletes it once you've saved a recovery key, or after 7 days." Then Almend overwrites it with zeros and deletes it.

That is not a secure erase. The caveat above about solid-state drives, copy-on-write file systems, snapshots and backups applies to this copy too: an old copy of the database can remain in a backup made before then. Disk encryption is what protects those.

## The recovery key

The recovery key opens your data again if your computer's keychain loses Almend's key, for example after a reinstall, a new user account or a restored backup. It looks like 14 groups of four letters and digits.

- Almend shows it once, after the first encrypted start, and any time you choose **Make a recovery key** in Settings. It doesn't keep it and can't show it again.
- Save it somewhere that isn't this computer: **Copy**, **Save as a file…** or **Print…**, then choose **I saved it**. A key you copy is removed from the clipboard after 60 seconds if it is still there. Where your system lets Almend read the clipboard, that is; a clipboard manager or a paste into another app is out of Almend's reach. A file you save is readable by you only on macOS and Linux; on Windows it has its folder's permissions, and a synced folder copies it off your computer.
- **Once you choose I saved it, a new key stops the old one working** for the data folder as it is now. **Not now** keeps the old one. A backup of the data folder made before then still opens with the old key. A new key doesn't make an exposed key safe: your data stays encrypted with the same data key.
- Saving a recovery key deletes the copy from before encryption at once.
- Without your keychain's key and without the recovery key, nobody can read your data, including you. Almend has no way around it.

## When Almend can't open your data

If the keychain has no key for your database, or has one that doesn't open it, Almend opens a window, "Almend can't open your data", and nothing is changed. You have three choices:

- **Open my data:** type your recovery key (spaces, dashes and capitals don't matter). If it opens the data, Almend keeps a new key in the keychain and starts again. A key that is not formed like a recovery key, or doesn't open this data, is told apart in the message. Your data isn't changed and the key you typed keeps working, but Almend offers you a new recovery key at the next start, because this one has now been typed.
- **Restore from a paired Node:** if you paired a Node, your chats and projects are also there. This opens the help for a lost or broken computer.
- **Start with an empty Almend:** moves your old data aside, as `…set-aside-<time>` files in the same folder, and starts as a new install. Nothing is deleted, and the moved files are still encrypted, except the copy from before encryption if it was still there. Choose it only when you have no recovery key and no Node. It can't be followed by **Open my data**: the window offers one or the other.

If a file named `…set-aside-<time>` is already in the folder, Almend says so and gives its path. It may be an earlier copy of your data: move it somewhere else, then open Almend again.

If the data folder can't be read at all (a drive that isn't connected, or no permission), Almend says so and offers **Try again**. It touches nothing.

## Delete all local data

**Settings › General › Delete local data** removes everything stored on this computer and destroys Almend's copy of the key:

- The database and its files, the copy from before encryption (overwritten with zeros first), anything set aside by **Start with an empty Almend**, and the keychain entries for their keys.
- The recovery key opens nothing on this computer afterwards: what it opened is deleted.
- A backup or snapshot of the data folder taken earlier is unreadable unless it also holds your keychain, or you still have a recovery key, because the copy of the file that holds the wrapped key is in the backup too. That is the protection Almend relies on, not removing bytes from the disk.

The confirmation says "Almend restarts to finish deleting." If anything fails, Almend tells you and you can try again, and it never deletes data you went on using. If it says it couldn't undo the deletion it started, close Almend: it finishes deleting your data the next time it opens. After it finishes, Almend is a new install, with a new key. Your accounts with providers, and data a Node holds, aren't affected: see [Privacy and your data](privacy.md#delete-all-local-data).

## What to do

1. [Turn on disk encryption](disk-encryption.md) if Settings says **Not encrypted** for your computer's disk.
2. Save a recovery key somewhere that isn't this computer.
3. Keep your login password private, because it protects the keychain.
