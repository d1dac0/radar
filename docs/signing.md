# Code signing

Decided on 2026-12-11 (issue #95): **Radar's builds stay unsigned for now.** Revisit when one of the triggers below happens.

## What signing would buy

Windows and macOS warn before opening an app from an unknown publisher. Today a user has to click **More info, Run anyway** (Windows SmartScreen) or right-click and **Open** (macOS Gatekeeper). Some people stop there. Signing removes or softens that warning and proves the download came from this project.

## What it would take

| | Windows | macOS |
| --- | --- | --- |
| What is needed | A code-signing certificate, or Azure Trusted Signing | An Apple Developer Program membership, then signing and notarizing each build |
| Yearly cost (2026, approximate) | Azure Trusted Signing about US$120; an OV certificate about US$200 to 400; EV more | US$99 |
| Identity checks | The publisher's identity is verified; Trusted Signing needs an organisation or an individual with a verified identity | An Apple ID with the owner's legal name |
| In CI | The certificate or Azure credentials become repository secrets, used only by the release job | A Developer ID certificate, its password and an app-specific password become repository secrets; `codesign` and `notarytool` run in the macOS job |
| Warning afterwards | An OV certificate still warns until it builds reputation; Trusted Signing and EV build it faster | Gone once notarized |

## Why not now

- Radar has one maintainer and few users; the cost is yearly and personal.
- Signing ties the project to the owner's legal name and puts long-lived credentials in CI, which is a new thing to protect.
- The warnings are documented in the README, and each release has `SHA256SUMS`, so a careful user can check a download today.
- Nothing about this is hard to reverse: signing can be added to `release.yml` at any time without changing how Radar is built.

## When to revisit

- Users report giving up at the warning, or ask for signed builds.
- Radar is packaged for a store (Microsoft Store or the Mac App Store), which signs as part of publishing.
- Another maintainer or an organisation takes on the cost.

## If it is done later

1. Windows: set up Azure Trusted Signing and add a signing step after the Windows build, with the credentials as secrets that only the release job can read.
2. macOS: join the Apple Developer Program, sign `Radar.app` with a Developer ID certificate, notarize it with `notarytool`, and staple the ticket before zipping.
3. Update the README's download section to drop the warning steps.
