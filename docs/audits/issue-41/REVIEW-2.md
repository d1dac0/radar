# What are we missing? Second review

Issue #41, run again on 2026-12-11 after Sprint 5 closed and Radar gained five languages. This review looks at performance, memory, user experience, data safety and release engineering. The first review is [REVIEW.md](REVIEW.md); nothing it raised and that is now done is repeated here.

## How it was done

- Three separate read-throughs of the code: performance and memory, user experience, robustness and release engineering.
- The main claims of each were checked against the code a second time before they went in this report.
- The release build was measured on Windows 11, opened without keyboard focus against a local sample server. The pointer and the wheel were moved by messages to Radar's own window.

## What was measured

At rest, with one result and its README open:

| What | Result |
| --- | --- |
| Time until the window exists | 0.3 s |
| Memory | 59 MB working set, 74 MB private |
| CPU while idle for 30 s | 31 ms |
| Threads | 66 |
| Program size | 17.1 MB |

With longer result lists:

| Results | Memory | CPU per pointer move over a row | CPU per wheel tick in the reading pane |
| --- | --- | --- | --- |
| 12 | 59 MB | 4 ms | 4 ms |
| 100 | 65 MB | 6 ms | 7 ms |
| 1,000 | 123 MB | 48 ms | 47 ms |
| 5,000 | 367 MB | 236 ms | 244 ms |

A frame at 60 per second has 16 ms. Radar is inside that at 100 results and far outside it at 1,000.

## Blind spots

1. **Radar is only fast because search is down.** The seed-node fallback caps a search at 100 results. The search service path and the Saved list have no cap, the list builds every row on every draw, and a hover, wheel tick or arrow key redraws the whole window. The day search.radicle.xyz answers in full, scrolling a README stutters because of the list beside it. (#123)
2. **The saved index can be displaced.** The file is shared with rad-meta and parsed strictly. One entry in a shape Radar doesn't know makes the whole file "damaged": Radar backs it up, starts empty, and the next Save writes a one-entry file over it. Save also flips whatever is in the file instead of setting what the user sees, so a second window can turn a Save into a Remove. (#124)
3. **A crash leaves nothing.** There is no panic hook. A release build has no console, so the window vanishes and the log stays empty. (#125)
4. **It can't work on an office network.** The HTTP client ignores proxy variables and trusts only its bundled certificates. Behind a proxy or TLS inspection Radar says "search is down" for good. (#126)
5. **The keyboard promise is not kept.** The README says the keyboard alone is enough, but no key scrolls the reading pane, and the start screen's suggestions can't be reached with Tab. (#128)
6. **A glance elsewhere costs the search.** Opening Saved or Latest throws away the query, the results and the open result. Each keystroke blanks the list and closes what is being read. (#129)
7. **The outage path, the everyday path, is slower than it needs to be.** Every two minutes one search waits for the dead service first. One repository missing on the first node moves every later request to another node for the rest of the session. (#127)
8. **Issues and patches are stubs.** A title, a description and two ids, with no repository name and no way to its repository. (#130)
9. **The log can hold what you searched for**, and the README asks people to attach the log. (#135)
10. **Release archives lack the licence notices** of about 400 bundled crates, and the built programs are never started before they are published. (#134)
11. **Translation is nearly, not fully, done.** Eight texts are still English in the code, and notices already on screen keep the old language after a switch. (#132)
12. **There are no settings.** Theme, seed nodes and turning the update check back on all need a variable or a hand-edited file. No control has a tooltip. (#136)

## What is already sound

- Start-up, idle CPU and memory at rest are good, and there is no growth while idle.
- README parsing runs off the interface thread, and long Markdown READMEs draw only what is in view.
- Late answers are dropped, typing is debounced, and details load only where the selection rests, with a 50-entry cache.
- The index, the window's place and the update file are written by temporary file and rename, and a damaged index is copied before anything is written.
- Ids are validated before they reach an address or `rad clone`; links open only for http, https and mailto; pictures are never fetched; no telemetry.
- CI runs format, lint and tests on three systems, with pinned actions and a weekly audit.

## Pre-mortem

*Six months on, search.radicle.xyz is back and Radar gets worse reviews than when it was down. Why?*

A search for "rust" returned four thousand results. Memory climbed past 300 MB and the reading pane, the reason people liked Radar, lagged a quarter of a second behind the wheel. People blamed the README renderer; the cause was the list next to it, rebuilt in full on every tick.

A rad-meta update started writing a new kind of entry into the shared index. Radar called the file damaged, showed a toast for eight seconds, and on the next Save replaced forty bookmarks with one. The copy was sitting beside it under a `.bad` name nobody saw.

Someone at a company tried Radar behind a proxy and saw "search is down". Someone else had it close without a word on one README; the log they attached was empty apart from their last search terms. A keyboard user reached the first screen of a README and could go no further.

None of these needed new features to prevent. They needed the list drawn by view, a lenient reader for a shared file, a panic hook, two build features, and five key bindings.

## Hard questions

### Core loop
1. When search returns thousands of results, is the answer a faster list, a cap with "load more", or both?
2. Should an issue or patch open its repository's view with the item highlighted, instead of a pane of its own?
3. Is search-as-you-type worth sending partial queries to a public service, or should Enter be the default?

### Coming back
1. Do recent searches and a refreshed Saved list give a reason to return, or does that need "what changed since you last looked"?
2. Should Saved be Radar's own file, with rad-meta's read and merged, so another tool can't break it?
3. Is a settings panel worth its upkeep while there are four settings?

### Edge cases in use
1. What should Radar do on a network that needs a login page or a proxy password?
2. What happens at 200% scaling and in Windows contrast themes? Still not checked.
3. Who reviews the Chinese, Spanish, French and Portuguese texts?

### Technical limits
1. Sixty-six threads at rest: which are gpui's, and does it matter on a small machine?
2. Which Linux versions can run the release build? It is built on the newest Ubuntu image.
3. A 17 MB program: is fat LTO and one codegen unit worth a slower release build?

### Scope creep
1. Comments, state and labels for issues and patches would need another seed-node API. In or out?
2. Is a find-in-page, a table of contents and syntax colours the start of a Markdown reader nobody asked for?
3. Does a settings panel invite seed-node management, and then node management?

## What to do

Filed as #123 to #139 under epic #140, milestone "Sprint 6: Scale, safety and everyday use".

1. First: #124 (saved index), #123 (list speed), #128 (keyboard reading), #129 (keep the search).
2. Then: #125, #126, #127, #135, #132, #133, #130, #131, #137, #134, #136.
3. Later: #138, #139.

## Not checked

- macOS and Linux. All measurements are from one Windows 11 PC.
- A long session with real use. Memory was measured at rest and after about 100 pointer and wheel events.
- The one-block README and long-description findings (#133) come from reading the code, not from a measurement.
- How search.radicle.xyz fails (at once or by timeout) and how many results it returns: no requests were made to outside services.
- That a background panic ends the process on every system; that was read from gpui's Windows code only.
