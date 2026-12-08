Roughly, in working sessions rather than calendar time, since the pace is set by your hand-testing (I can't see the GUI) more than by the coding. One session means one feature built, tested by you and committed, as we've been doing. These are estimates from how the work has gone so far, not measurements.

| Milestone | What it includes | Rough effort |
|---|---|---|
| **Incremental core** | The current branch | Done, pending your test |
| **Navigation** | Fuzzy file finder, project-wide search, file watcher | 3–4 sessions |
| **Language intelligence** | LSP completion, hover, go-to-definition | 3–5 sessions |
| **More languages** | Extra grammars and servers | About 1 session per handful |
| **Settings** | A settings file (font, tab width, theme) | 1 session |
| **Multiple cursors** | Cursor and selection become lists throughout the editor model | 2–3 sessions |
| **Split panes** | More than one visible document view | 2–3 sessions |
| **Ecosystem** | Snippets, embedded terminal, plugin API | Snippets 1–2, terminal 4–6, plugins open-ended |

- **Navigation** is cheap because the finder can reuse the command palette's fuzzy matching and UI.
- **Language intelligence** needs two prerequisites: asynchronous request/response handling (today only `initialize` waits for a reply) and keeping more than one document open in the server. Both are counted in the estimate.
- **Multiple cursors** is the riskiest item for regressions, since every editing operation is affected. The new single edit primitive helps a lot here.
- **Ecosystem**: a terminal means a PTY plus a terminal emulator, and a plugin API is a design project in its own right; I'd count that one in weeks.

**In calendar terms:** a comfortable daily driver for Rust (navigation, language intelligence and settings) is about 8–10 sessions. At the recent pace of one to three features a day when you test promptly, that is one to two weeks. Something that broadly resembles Zed or VSCode, adding multiple cursors, splits and several languages, is perhaps a month. The terminal and plugins come on top of that.

I'd do navigation first, then language intelligence: that is the point where it becomes usable for real work, and real use will then tell you what to prioritise next.
