# Radar and the `rad` command

Decided on 2026-12-11 (spike #97).

## The question

Radar reads public web APIs only. Someone who uses Radicle also has the `rad` command and a local node. Should Radar use them?

## What is on a Radicle user's computer

Checked against `rad` installed on the owner's PC:

- `rad` on the PATH (here from `cargo install`, so `~/.cargo/bin/rad`).
- `~/.radicle` (or `$RAD_HOME`) holding `config.json`, `keys/`, `node/` and `storage/`.
- `storage/` has one folder per repository the node has, named by the repository id without `rad:` (for example `z3RPhPqoTFPGYsXnhVvZznQBNbnQK`).
- `rad ls` lists repositories you created or forked; `rad ls --seeded` lists all seeded ones.

## Options

| | 1. Stay web-only | 2. Clone button that runs `rad` | 3. Read the local node |
| --- | --- | --- | --- |
| What the user gets | Copy the clone command (today) | One click to clone into a folder | Results already on this computer are marked |
| Cost | None | Small: find `rad`, folder picker, run one command, show the result | Small: list one folder's names |
| Risk | None | Runs an outside program: must use a validated id and no shell; `rad` may prompt or need a running node | Reads a folder only. The layout could change between Radicle versions, but a miss only hides the badge |
| Without `rad` | Same | Button hidden, copy line stays | Nothing shown |
| Platforms | All | All, once `rad` is installed | All |

Not considered further: managing the node (starting it, seeding, following peers). That would turn Radar into a node manager, which `rad` and the node already are.

## Decision

Do **3 and 2**, in that order, and keep 1 as the fallback for everyone without Radicle:

1. **#107:** mark results that are already on this computer by reading `storage/`. It is read-only, cheap, and useful to every Radicle user at once.
2. **#108:** add a Clone button when `rad` is on the PATH. It runs `rad clone <rid>` directly, without a shell, in a folder the user picks, with an id that already passed validation. The copy line stays.

Out of scope: anything that writes to the node or changes its configuration.
