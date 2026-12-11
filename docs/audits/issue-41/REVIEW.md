# What are we missing?

Issue #41, a product review written on 2026-12-11, after v0.1.0 was released and both code audits were fixed. It looks at Radar as a product lead, a technical director and a producer would.

## Blind spots

1. **The main data source has never worked.** search.radicle.xyz has refused connections since the project began. Everything a user can do today runs through one seed node, `iris.radicle.xyz`, and an endpoint radicle-httpd does not document. Issues and patches can't be searched at all while the service is down. (#90)
2. **Nobody with v0.1.0 will get a fix.** The app shows no version and never checks for a new one; all 24 audit fixes came after the release. (#94)
3. **The first screen is an error.** Because of (1), a new user's first sight of Radar is an outage notice. (#96)
4. **Who is it for?** People who use Radicle have the `rad` command and a node. Radar ignores both and only copies a clone command. Its job next to the CLI hasn't been decided. (#97)
5. **Downloads ask for trust they can't earn.** Builds are unsigned, so Windows and macOS warn on first open, and there's nothing for Intel Macs or ARM Linux. (#95)
6. **No trail when it breaks.** Release builds have no console and no log. (#91)
7. **Accessibility is claimed, not tested.** Every control has a role and label, but nobody has used it with a screen reader. (#98)

## Pre-mortem

*Six months on, Radar has a handful of downloads and no returning users. Why?*

People found it on GitHub and downloaded the Windows zip. SmartScreen warned about an unknown publisher and many stopped there. Those who carried on saw a red notice saying the search service was unreachable, searched for one thing and assumed the app was half-broken. Mac users on Intel couldn't run it at all.

Then iris was upgraded, `/repos/search` changed, and search stopped for everyone. A fix went out within a day, but nobody on v0.1.0 knew it existed, and there was no log to send with a bug report, so the reports that did arrive said only "it doesn't work".

The Radicle users it was meant for already had `rad`. Radar couldn't clone, didn't know what they had seeded, and offered bookmarks in a file they never opened elsewhere. It was a nicer website, and they already had the website.

Root causes: one point of failure in the only working path, no update path, an unexplained first impression, and an unclear reason to exist next to the CLI.

## Hard questions

### Core loop (search, read, save, open)
1. If search.radicle.xyz never comes back, is Radar a seed-node browser, and should it be designed as one?
2. Is "save" worth anything if the saved list only lives on one machine and in rad-meta's file?
3. What does a user do after reading a README in Radar that they couldn't do on the website?

### Coming back
1. What would make someone open Radar a second time: new activity on saved repositories, new patches, a digest?
2. Should Radar remember recent searches?
3. How will users hear about a new version? (#94)

### Edge cases in use
1. What does Radar show when every source fails at once, including on first start?
2. How does someone with a slow or metered connection use it?
3. What happens with a screen reader, high contrast or 200% scaling? (#98)

### Technical limits
1. Which seed nodes are we allowed to rely on, and what load is polite? (#90)
2. When GPUI changes its API, who upgrades it and how often?
3. Do we pay for code signing, and who holds the certificates? (#95)

### Scope creep
1. Writing (comments, opening issues) would need identity and a node. Is that ever in scope?
2. Does integrating `rad` turn Radar into a node manager? Where does it stop? (#97)
3. Is Linux packaging (Flatpak, AppImage, distro packages) worth the upkeep for a small audience?

## What to do

The findings are filed as issues #90 to #98 under epic #99, in milestone "Sprint 5: Reach, trust and recovery". In order of what to do first:

1. #90: more than one seed node, so the only working path isn't a single point of failure.
2. #94: show the version and point to new releases.
3. #91: a log file.
4. #96: a first run that explains itself.
5. #97: decide Radar's job next to `rad` before adding features.
6. #95, #98, #92, #93.
