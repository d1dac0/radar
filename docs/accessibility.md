# Accessibility

Last checked on 2026-12-11 (#98).

## How it was checked

Windows screen readers (NVDA, Narrator, JAWS) read an app through UI Automation. Radar's window was opened in the background, against the sample server, and its UI Automation tree was read with `dev/a11y-tree.ps1`. Up and Down were sent to the window as window messages. The window tests read the same tree through gpui (`window.debug_a11y_tree_json`), so each finding below has a test that guards it.

**Not done:**

- **NVDA, by ear.** NVDA is not installed on the machine used, so no one has listened to Radar yet. The tree shows what NVDA is given, not how it phrases it.
- **VoiceOver on macOS.** No Mac was available.
- **Orca on Linux.** Not tried.

## What was wrong, and what changed

The tree before the fixes held 24 elements: the window, buttons and tabs. It had no search box, an empty Results list and no text.

| Problem | Bug | Now |
| --- | --- | --- |
| The search box was missing | #112 | A text field named "Search Radicle", with what is typed as its value |
| The Results list was empty to a screen reader | #113 | Each result is a list item: its title, kind, saved and on-this-computer state, and when it changed; its preview is the description; "selected" and its position, such as 2 of 12 |
| The active view, tab and Save state were silent | #114 | Views and tabs report "selected" and include their count; Save is a toggle, "pressed" when saved |
| The reading pane's text could not be read | #115 | The title is a heading (level 1), the README's name a heading (level 2), README headings keep their level; the kind line, description, counts and README paragraphs are read out. On Windows a label's words come from its value, so labels carry both |
| Names that sound alike | #116 | "Latest repos" and so on in the sidebar; "Copy RID"; each delegate's copy button names the delegate; each copy button's description is the value it copies |
| Status messages, errors and toasts were silent | #117 | The list header is a status ("Results for "sample": 12 results", "Searching…"); empty states and the fallback notice are statuses; search errors, README failures and toasts are alerts |

## Keyboard

Added in #128, and covered by window tests:

- Page Up, Page Down, Home, End and Space scroll the reading pane. The pane is a tab stop named "Reading pane". Space scrolls only when the pane, the results list or nothing in particular has the keyboard: in the search box it types a space, and on a button it presses the button. In the search box Home and End move the cursor; Page Up and Page Down still scroll the pane.
- The start screen's suggestions are buttons ("Search for heartwood"): Tab reaches them, Enter or Space starts the search and puts the keyboard in the search box.
- Esc in the search box clears it. A clear button (×) sits in the box while it has text.
- The language list closes with Esc, which gives the keyboard back to the language button, and when focus moves out of the list. Opened with Enter, the list takes the keyboard on the language in use, and Up and Down move between the languages.
- Ctrl + (or Ctrl =), Ctrl - and Ctrl 0 (Cmd on macOS) make the reading pane's text bigger, smaller or normal, from 80% to 200%, and Radar keeps the size. Each code block's **Copy** button is a tab stop named "Copy code", and says "Code copied" for a moment after a copy.
- The Settings panel (#136) is a dialog named "Settings". Opening it puts the keyboard on the theme in use; Tab, Shift Tab, Up and Down go round its controls and do not leave it; Esc or its close button closes it and gives the keyboard back to the Settings button. The themes and languages are radio buttons that say which is picked, and the update check is a check box that says whether it is on. A setting an environment variable holds is dimmed, skipped by Tab, and a note under it names the variable. Each keyboard shortcut in its list is read as "keys: what they do".
- Icon buttons, result titles, the RID line and the copy lines show their full text in a tooltip when the pointer rests on them. Screen readers already hear the full text as the control's name or description.
- The sort list above the results (#149) works the same way: the sort button is named "Sort by: Seeders" and so on, says whether the list is open, and each choice is a radio menu item marked when it is in use. Esc or moving focus away closes it.
- In Most seeded and Featured each result says its seed count ("heartwood, repository, 21 seeds"), and with Recently updated when its last commit was. The list header adds the sort when it is not the list's own order ("…: 30 results, sorted by Open issues"). When a node did not rank its answer, a status above the list says so.

What the keyboard still can't do:

- **Follow a link inside a README or a description.** Links open with a click only; they are not tab stops.
- **Select or copy the reading pane's text.** Its blocks of text are not tab stops, so Ctrl A and Ctrl C work in one only after a click. The pane's copy buttons (RID, link, clone command, commit, delegates) do work from the keyboard.

## Motion

With Windows' **Animation effects** turned off (Settings, Accessibility, Visual effects), or with `RADAR_REDUCE_MOTION=on`, the loading placeholders stand still and scrolling jumps instead of gliding. On macOS and Linux only the variable does this: gpui doesn't report those systems' setting.

## Known limits

- **Up and Down from the search box.** The selection moves, but screen readers don't announce it, because the keyboard is still in the search box. Press Tab to move to the results list; there, Up and Down announce each result.
- **Long READMEs** draw only the part near the view, so only that part is in the tree. Scroll to read further.
- **README lists and tables** are read as their paragraphs, without "list" or "table".
- **Announcements:** whether alerts and statuses are spoken when they appear depends on the screen reader. That needs checking by ear.

## Checking again

1. `cargo build`
2. `python dev/mock_search.py` (the sample server)
3. `powershell -File dev\a11y-tree.ps1 -Out target\a11y.txt`. Add `-Keys "Down,Down"` to move the selection first.
4. Read `target\a11y.txt`: every control and every piece of text should have a name.
