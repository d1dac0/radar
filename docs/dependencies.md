# Dependencies

## How updates arrive

- **Dependabot** opens one grouped pull request a week for Rust crates (minor and patch versions) and one for GitHub Actions. Major versions come as their own pull requests.
- **The Advisories workflow** runs `cargo audit` when `Cargo.toml` or `Cargo.lock` changes, on every Monday, and on demand. It fails when a dependency has a known vulnerability.

## Licences

- **CI** runs `cargo deny check licenses` on every pull request. It fails when a crate's licence is not on the allow list in `deny.toml`. Today the tree uses MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC, Zlib, Unicode-3.0, CDLA-Permissive-2.0 (the Mozilla root certificates in `webpki-roots`), MPL-2.0 (`option-ext`, `dwrote`) and CC0-1.0. A crate that offers a choice, such as "MIT OR Apache-2.0", passes when one of them is on the list.
- **Each release archive** carries `THIRD-PARTY-LICENSES`, written by `cargo about generate` for that build's target from `about.toml` and `about.hbs`. It lists each licence once with the crates that use it.
- A new licence is added to both `deny.toml` and `about.toml`, in its own pull request, after reading it: it has to let Radar be shared under MIT with the notices in `THIRD-PARTY-LICENSES`.

## GPUI is pinned

`gpui` and `gpui_platform` are fixed at 0.3.0 and Dependabot ignores them. GPUI decides the Rust toolchain (`rust-toolchain.toml`), and a new version usually changes APIs Radar uses across the interface. Upgrade it by hand, in its own pull request, with the window tests and a screenshot check.

## When an advisory appears

1. Update the crate if a fixed version exists (`cargo update -p <crate>`).
2. If the fix needs a GPUI upgrade or does not exist yet, decide whether Radar is exposed: does it call the affected code with untrusted input?
3. Only if it is not exposed, accept it: add the advisory id to `.cargo/audit.toml` under `[advisories] ignore` and record it in the table below with the reason and the date.

## Accepted advisories

| Advisory | Crate | Why it is accepted | Date |
| --- | --- | --- | --- |
| None | | | |
