# List of blocked models (#1248)

`denylist.json` lists models Almend won't use or download. It ships with the app and changes
only with a release. The app reads it only if `denylist.json.sig`, an Ed25519 signature over its
exact bytes, checks out with the key in `denylist.pub` (the same check as the Connect
catalogue's, `dn_tools::catalogue::verify`). A list that doesn't check out blocks nothing, and
the Models page says so; there is no unsigned fallback.

- **Format:** `format` (1), `serial` (higher with every list), `issued` (`YYYY-MM-DD`) and
  `entries`. An entry has `repo` (`publisher/repo` on Hugging Face), optionally `file_sha256`
  (one file; without it the whole repo), `reason` (one short sentence, shown to the person) and
  `listed` (`YYYY-MM-DD`). `dn_models::denylist::parse` checks every field.
- **Matching:** by repo, case-insensitive, and for an entry with a file hash, by that hash.
  Catalogue models are matched with their pinned hash; files found on a computer by repo only
  (their hash isn't known without reading them). Add a model from Hugging Face refuses a
  blocked repo before downloading; a file-hash entry is enforced for catalogue models only, so
  the list names whole repos where it must also stop a file added from Hugging Face.
- **Age:** more than 30 days after `issued`, the Models page warns that the list is old.
- **Keys and signing:** the owner's key and steps are in [docs/releasing.md](../../../docs/releasing.md)
  ("Blocked-models key"). `denylist.pub` is empty until the owner makes a key; `build.rs` refuses
  anything but empty or 64 hex digits. `denylist.json.test-sig` and `test-key.pub` are the test
  key's: after editing the list run `node scripts/models/denylist.mjs sign --test`.
