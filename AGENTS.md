# Working rules for agents

Radar is a Rust desktop app (GPUI) that searches the Radicle network. The repository is `d1dac0/radar`; work is tracked in its GitHub issues (epics, stories, sprints as milestones).

## Before starting a task

1. Look at the working tree, the current branch and the open pull requests: `git status`, `gh pr list -R d1dac0/radar`.
2. Skip an issue that is assigned to someone else or that another session is already working.
3. Work on a branch, never on `main`. `main` takes changes only through a pull request with green checks.

## Commands

- Every `gh` command names the repository: `gh issue view 12 -R d1dac0/radar`.
- Commit with the repository's own identity (`d1dac0` and its GitHub no-reply address). Never put a personal email in a commit.
- Never edit source files with Windows PowerShell 5.1 (`Get-Content`/`Set-Content`): it garbles UTF-8.

## "Log this"

When the owner says "log this" about something seen while using the app, file it as a story, or add a dated comment to the story that already covers it. Then fix it. A report from use reopens a closed story if that story's acceptance criteria are not met.

## Verification

- Run all three before a pull request: `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, `cargo test --locked`.
- A fix comes with a test that fails without it.
- Tests never touch real user files: not `~/.rad-meta-index.json`, not Radar's `window.json`. Use temporary paths and the fake `Backend`.
- Tests that need the live services are `#[ignore]`d and run by hand: `cargo test -- --ignored`.
- The pull request says which tests ran and what was **not** checked. Don't claim a check that didn't happen.

## Checking the interface

- Use `dev/screenshot.ps1`. It opens Radar without keyboard focus (`RADAR_BACKGROUND=1`), so it cannot catch what the owner is typing. Never open a window that takes focus, and never drive the owner's mouse or keyboard.
- Stop only the processes you started.
- A change to the interface is checked in both themes (`RADAR_THEME=light|dark`) and with the keyboard alone.

## Pull requests and merging

- One pull request per story or small group of related stories, with `Closes #N` for each.
- List every choice you made on your own under **Assumptions**.
- When the work is complete, verified and its checks are green, squash-merge it without asking again.
- Merging does not authorize anything else: not a release tag, not a post outside this repository, not the next story.

## After a merge

1. Confirm each issue closed. Close it by hand with a comment if it didn't.
2. Tick it in its epic's checklist; close the epic when every story is done.
3. Read the open issues again before picking the next one.

## Standing audits

The stories titled "Standing story: ..." are run only when the owner asks. Never take one as the next story.

## Writing

Write issues, pull requests, comments and docs in plain language. No AI attribution lines anywhere: no "Generated with", no `Co-Authored-By` trailer for a tool or model.

## Outside services

- Don't probe endpoints with chained `curl` commands on the owner's Windows PC; the antivirus flags them. Check services from tests.
- Keep the owner's name and email out of requests to outside services.

## Owner authorizations

Standing permissions the owner has given, with the date. Anything not listed needs asking.

| Date | Authorization |
| --- | --- |
| 2026-12-11 | "auto merge": squash-merge your own finished pull requests on this repository once checks are green. |
