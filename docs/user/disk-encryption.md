# Turn on disk encryption

Almend keeps your chats, projects and settings in a folder on your computer. Whoever can read your computer's disk can read that folder. Disk encryption locks the whole disk, so a lost or stolen computer's disk can't be read without your password. It protects everything on the disk, not only Almend.

**Settings › General › Stored on this computer** shows what your system says about it. Almend only reads this. It changes nothing and never stops you from using the app.

Almend also encrypts its own database, with a key in your keychain. That is a smaller protection and does not replace disk encryption: see [Encrypted data](encrypted-data.md).

## What it does and doesn't do

- It protects a computer that is off, or locked and stolen, and a copy of the disk taken from it.
- It doesn't protect a computer that is on and unlocked, a program running as you, or someone who knows your login password.
- Keep the recovery key it gives you somewhere safe and away from the computer. Without your password and the recovery key, the disk can't be read by anyone, including you.

## On a Mac: FileVault

1. Open **System Settings › Privacy & Security** and choose **FileVault**.
2. Choose **Turn On**, then choose how to unlock your Mac if you forget your password: your iCloud account or a recovery key. Write a recovery key down and keep it away from the Mac.
3. Restart if the Mac asks you to. Encrypting continues in the background while you work.

A Mac with Apple silicon encrypts its storage with its hardware, but without FileVault the Mac unlocks it at start, so a stolen Mac's data can still be read. FileVault ties it to your password.

## On Windows: Device encryption or BitLocker

- **Device encryption** (on many computers, including some with Windows Home): open **Settings › Privacy & security › Device encryption** and turn it on, if your computer offers it. It may ask you to sign in with a Microsoft account, which keeps the recovery key.
- **BitLocker** (Windows Pro, Enterprise and Education): search for **Manage BitLocker** in the Start menu and choose **Turn on BitLocker** for the drive Windows is on. Save the recovery key somewhere other than that computer.

Almend can't read BitLocker's state without administrator rights, so on Windows its line says **Can't tell**. Check in the places above.

## On Linux: LUKS

Disk encryption is chosen when a system is installed: the installer offers to encrypt the disk (LUKS). Turning it on for a system that is already installed usually means reinstalling or following your distribution's guide. Back up first.

An encrypted home folder (ecryptfs or fscrypt) protects only that folder, and Almend can't see it, so its line may say **Can't tell** even when your folder is encrypted.

## What Almend's line says

| Line | Meaning |
|---|---|
| **Encrypted (FileVault)** or **Encrypted (LUKS)** | The system says the disk is encrypted. |
| **Not encrypted** | The system says it isn't. Follow the steps above. |
| **Can't tell** | Almend couldn't read it, and says why under it. It doesn't mean the disk is unencrypted. |

Almend's data folder is on the disk the line is about. If you moved it to another drive, check that drive too.
