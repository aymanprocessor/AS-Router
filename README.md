<img src="assets/icon.png" width="96" alt="">

# AS Router

A Windows program that manages the Wi-Fi access list of a D-Link DSL-224 router, without opening the
router's web page.

**[Download the latest version](https://github.com/aymanprocessor/AS-Router/releases/latest)**:

- `AS-Router-Setup.exe` installs it for your Windows account, in Arabic or English.
- `as-router.exe` is the program alone, and runs without being installed.

It changes the page *Advanced Wireless > Access Control* of the router. That page controls Wi-Fi
devices only, not the ones connected by cable.

## What it does

- Shows the devices on the network, and adds their MAC addresses to the access list or removes them.
- Switches the list between *Off*, *Allow listed* and *Deny listed*. Before *Allow listed* is turned
  on, you choose which devices to keep, and they are added first.
- Shows which devices a change would disconnect and asks you to confirm. It does not let you
  disconnect the computer it runs on.
- Reports success only after reading the list back from the router.
- Lets you give devices your own names.

## Privacy and security

- The password stays in memory, unless you choose *Save*. Then the Windows Credential Manager keeps
  it, encrypted for your Windows account, under the name `AS Router`. It is never written to a file.
- The names of the devices are in `%APPDATA%\AS Router\names.txt`. They are not sent to the router.
- The program asks GitHub for a new version when it starts. You can turn this off in *About*. An
  update is installed only when you click, and only if its signature is valid.
- The router's page uses HTTP without encryption, so the password crosses your local network in a
  readable form. This is also true when you use the page in a browser.

## Development

```
cargo build --release            # target/release/as-router.exe
cargo test                       # uses a fake router, never a real one
cargo run --example fake_router  # a fake router for trying the window
cargo run --example inspect -- 192.168.1.1 admin   # shows how the router's pages are built, changes nothing
```

The setup needs [Inno Setup 6](https://jrsoftware.org/isinfo.php):
`ISCC scripts\setup.iss /Oout`.

If the path of the project is long and the linker fails with LNK1104, set `CARGO_TARGET_DIR` to a
short folder.

### Releasing a version

1. Change `version` in `Cargo.toml`, describe the version in `docs/RELEASE_NOTES.md`, and commit.
2. Push the commit, and then the tag `v<version>`.
3. `.github/workflows/release.yml` tests and builds the program, `scripts/release.ps1` signs it, and
   the release is published.

The secret signing key is in the GitHub secret `UPDATE_KEY`. If it is lost, installed programs can no
longer be updated. For the same reason, do not change `PUBLIC_KEY` in `src/update.rs`.

## License

MIT. The Inter font is under the SIL Open Font License, and the Phosphor icons are under the MIT
License. This program does not belong to D-Link.
