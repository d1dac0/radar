# Architecture audit

Issue #43, run on 2026-12-11 against `main` at the v0.1.0 tag, and re-checked against `main` after the fixes were merged.

## What Radar is, for this audit

A desktop app with no server of its own. It reads two outside services, keeps two small files on the user's disk, renders text it does not control, and is shipped as unsigned downloads built by GitHub Actions. There are no money paths and no accounts. The focus areas below follow from that.

| Area | Why it matters here |
| --- | --- |
| Shared state on disk | `~/.rad-meta-index.json` is shared with rad-meta; `window.json` is Radar's own |
| State between background work and the window | Searches and detail loads finish in any order |
| Outside services | search.radicle.xyz (down since the project began) and one seed node |
| Untrusted text | READMEs, descriptions and identifiers come from anyone on the network |
| Work on the UI thread | Large READMEs and long result lists |
| Data lifecycle | Files left by older versions |
| Release pipeline | What builds the public download |
| Diagnosability | What is left behind when something fails |

Not applicable: authorization (no accounts), money, compliance, database migrations.

## Diagnostics

All were isolated and non-destructive: temporary files, a fake backend, a separate copy of the repository, no real user file and no network.

| # | Check | Result |
| --- | --- | --- |
| D1 | Plant an unparsable 31-byte index, press save | The file was replaced by a 334-byte index holding one entry |
| D2 | Write an entry from "another program" while Radar is open, then save in Radar | The other program's entry was gone |
| D3 | Hold Down across 20 rows with a counting backend | 21 detail loads (two HTTP requests each) |
| D4 | Revisit 20 rows whose load failed | 0 new requests: failures were never retried |
| D5 | Open a 399,000-character README of 12,600 blocks (debug build) | 5.2 s to open, 14.4 s for two redraws |
| D6 | List Radar's cache folder on the owner's PC | A 3.9 MB catalogue file from an older version, never read or removed |
| D7 | Re-read `src/main.rs` and the workflows after the fixes | Errors still go to `eprintln!` with no console in release builds; one seed node; requests detached |

D1 to D5 ran as window tests in a separate worktree that was then deleted. D6 and D7 were reads.

## Findings

| Issue | Severity | Area | Finding | Status |
| --- | --- | --- | --- | --- |
| #69 | P1 | Shared state on disk | A damaged index is replaced; another program's saves are lost | Fixed in #80 |
| #71 | P1 | UI thread | A large README freezes the window | Fixed in #82 (release build: first frame 951 ms to 9 ms) |
| #70 | P2 | Outside services | A request for every row passed, no retry, no cache limit | Fixed in #83 |
| #72 | P2 | Release pipeline | Actions and tools not pinned, no checksums | Fixed in #88 |
| #73 | P2 | Data lifecycle | Old catalogue cache left on disk | Fixed in #87 |
| #90 | P1 | Outside services | The fallback depends on one seed node and an undocumented endpoint | Open |
| #91 | P2 | Diagnosability | Errors are invisible in release builds | Open |
| #92 | P2 | State between threads | Requests from a replaced search keep running | Open (the smaller part of #57 is fixed) |
| #93 | P2 | Keyboard | Arrow keys may stop working after clicking Retry | Open, seen only in a test |

Each issue has the evidence, a failure scenario, how to verify, the remedy and acceptance criteria.

### Related findings from the code review audit (#42)

The static review found the same risk areas from the other side and all 19 are fixed: the timestamp panic (#50), the stack overflow on nested Markdown (#51), unvalidated identifiers (#52), misleading links (#53), errors mistaken for outages (#54, #55), the false "no README" (#56) and the per-request HTTP agent (#57).

## What was checked and found sound

- The generation check that drops answers to replaced searches (after #81 it also guards the outage flag).
- Link schemes: only `http`, `https` and `mailto` reach the browser.
- Query strings are encoded; identifiers are validated since #79.
- Window placement is checked against the connected screens before it is restored.
- CI has read-only permissions; the release job alone can write, and only on a tag.

## Not covered

- Behaviour on a real Mac and on Linux desktops: CI builds and tests there, but nobody has used the app on them.
- A screen reader (filed as #98).
- The release steps that run only on a tag (version check, publish, checksums) have not run since #88.
