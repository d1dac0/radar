# Dependencies

## How updates arrive

- **Dependabot** opens one grouped pull request a week for Rust crates (minor and patch versions) and one for GitHub Actions. Major versions come as their own pull requests.
- **The Advisories workflow** runs `cargo audit` when `Cargo.toml` or `Cargo.lock` changes, on every Monday, and on demand. It fails when a dependency has a known vulnerability.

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
