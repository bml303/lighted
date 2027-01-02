# Changelog

What changed in each version, newest first. Every release has a version of its own (until 0.8.1, every pull request had one). Releases with a tag `vX.Y.Z` have downloads on the [releases page](https://github.com/bml303/lighted/releases).

## 0.15.0

**Tasks, project settings and links in the terminal.** A folder opened in lighted is a project, with its own tasks and settings.

- **Run Task…** lists commands from `.lighted/tasks.json`. Review the command and working directory, then confirm to run it in a new terminal tab. Task files do not run when a folder opens, and their working directories must stay inside it.
- **Open Project Settings** opens `.lighted/settings.toml`. Project values override global settings; omitted values inherit them. The project file can set indentation, format on save, inlay hints, sticky scroll, indent guides and the minimap. It cannot choose a terminal shell or language server command.
- **Terminal links** include OSC 8 links marked by programs, alongside links lighted finds in terminal text. HTTP(S) and local file targets can be opened; other URI schemes are ignored.
- **MCP bridge improvements**: tool calls can be cancelled, oversized stdin messages are bounded, and modern clients receive structured tool results while retaining the text result. The guide explains the deliberate boundary around editor-specific tools.

## 0.14.13

**Nothing new to see**: the test of links in the terminal no longer fails by chance on Windows. It looked for the link once, and Windows' console may be drawing the screen anew at that moment; it now waits until the link is underlined.

## 0.14.12

**Links in the terminal.** With **Ctrl** held (**Cmd** on a Mac), a web address or a file under the mouse is underlined, and a click opens it.

- **A file opens in a tab, at the place named**: `src/main.rs:12:5` as compilers write it, `main.ts(12,5)`, Python's `"x.py", line 12`, or the name alone. A path is looked for from the folder the shell is in, up to the project's folder; only a file that is there is a link. **Alt+-** goes back.
- **A web address** (`http://`, `https://`) opens in your browser.
- One broken at the terminal's edge into several rows is still one link. In a program that takes the mouse, a click with the key on a link opens it; anywhere else it goes to the program as before.

## 0.14.11

**The cursor no longer gets stuck in a wrapped line.** Where a long line wrapped at a space, **Down** (and **Shift+Down**, selecting) stopped at the start of its second row and went no further, and **Up** skipped the line's first row. Both now go through every row. The same fault could affect adding a cursor above or below (**Alt+Shift+Up / Down**) from such a place.

## 0.14.10

**A clearer title bar and a consistent terminal.** The custom title bar uses a theme-derived background that stays easy to distinguish in dark and light themes. Active and inactive editor tabs remain distinct in light themes, and the terminal window keeps lighted's dark palette while its tabs follow the selected theme.

- **Theme changes refresh terminal tabs:** tab colors are rebuilt when either theme color changes.
- **Input method preedit follows its actual input:** the palette and find bar no longer inherit terminal font metrics or colors while the terminal has focus.

## 0.14.9

**Dragging tabs shows where they will go.** Editor and terminal tabs are highlighted while dragged, with an insertion marker and a destination-pane highlight for cross-pane editor drops. The tab order changes only on release; dropping outside a tab strip cancels the move.

## 0.14.8

**Tabs and panes can be arranged by dragging.** Editor and terminal tabs can be reordered by dragging, and editor tabs can be dropped into another pane. Vertical pane dividers can be resized with minimum pane widths, and custom pane widths are kept in sessions; older session files remain compatible.

- **Numbered tab switching:** **Alt+1 … Alt+9** selects editor tabs in visible left-to-right order, and **Ctrl+1 … Ctrl+9** selects terminal tabs in their displayed order.

## 0.14.7

**Files and folders can be copied into the file tree.** Drop them on a visible tree row to copy them into that folder (or a file row's folder), or on empty tree space to copy them into the project root. With the tree focused, **Ctrl+V** pastes files and folders copied in the file manager into the selected folder, or the root. An existing name is asked about before it is replaced.

## 0.14.6

**A language server that fails to start says why.** One that was installed and exited at once was taken for not installed, and the status bar said how to install it.

- **The reason is in the status bar**, with the last line the server wrote to its error output: "C#: csharp-ls exited at start: You must install .NET to run this application." How to install a server is said only when it is not found.

## 0.14.5

**Files and pictures into the terminal**: copied or dropped, they arrive there as their paths, quoted where needed. A coding agent such as Claude Code takes a picture's path for the picture.

- **Copied files** are pasted as their paths: copy them in the file manager, then Ctrl+Shift+V in the terminal (Cmd+V on a Mac, Ctrl+V on Windows). Until now a Mac pasted their names alone, and Windows nothing.
- **Linux, under Wayland**: files can be dropped on the window, as they could under X11, on a Mac and on Windows. With the keyboard in the terminal their paths go there; otherwise they open in tabs.
- **On a Mac, pictures that are not files yet** can be dropped too: one dragged from a browser, or the thumbnail of a screenshot just taken. lighted saves it as a file first.

## 0.14.4

**Files in use on Windows**: a file or folder cannot be renamed there while another program has it open, a virus scanner say, often only for a moment. lighted now waits for that moment.

- **Rename…** and installing a language pack try for up to a second before they say that it did not work.
- **Saving** waits up to a fifth of a second before it writes into the file as it is, where a crash in the middle could cut it off. lighted's own files and the backups of unsaved changes wait as long.
- **Zig's language server**: the status bar says where `zls` comes from, and the guide which version to take and where to put it. This one is for all systems.

## 0.14.3

**Language servers for Vue and Astro**: errors, completions, hover, definitions and renaming in `.vue` and `.astro` files, for those who have their language packs (Get Language Pack…).

- **Vue** takes two servers, its own for the template and the styles and TypeScript's for the rest. lighted runs both, as one: `npm install -g @vue/language-server typescript-language-server typescript@6`.
- **Astro**: `npm install -g @astrojs/language-server typescript@6`.
- **Scripts in a Vue project** can import `.vue` files without an error, if Vue's server is installed.
- **TypeScript 6, not 7**: these servers, and the one for JavaScript and TypeScript, do not work with version 7. What the status bar says to install now asks for 6.

## 0.14.2

**Colors inside colors**: where a colored part holds others, each now has its own color, as in Zed. Until now the outermost one covered what was in it.

- **TOML** gains the most: values, numbers, `true` and the comments after them no longer have the color of the key.
- **Code in strings** is colored: `${…}` in JavaScript and TypeScript, Python's f-strings, `"$VAR"` in shell scripts.
- **Smaller changes**: strings and numbers in Rust's and Swift's attributes, the units in CSS, and the backticks in Markdown, which are grey now.
- **Vue and Astro** are new among the language packs (Get Language Pack…; 0.14.1 offers them too). In Vue's tags, attributes and their values now have colors of their own.

## 0.14.1

**Get Language Pack…**, in the command palette and the File menu: language packs downloaded by lighted itself.

- **Nothing to install first**: the packs come with their grammars built already, so git, Node, tree-sitter's tool and its compiler are no longer needed. Pick one from the list, and the files that are open have their colors at once. The list says what is installed, and what has a newer version.
- **Swift** is new, next to Java, C#, Zig and Svelte. Its language server, `sourcekit-lsp`, is started if it is there.
- lighted asks GitHub for the list when you run the command, and at no other time.
- The script `language-pack.sh` stays, for Zed extensions that are not in the list. The packs it makes now hold the licences of their grammars.

## 0.14.0

**Language packs**: languages lighted does not know, added without a new lighted (#119 to #122). A pack is a folder in the config folder, laid out as Zed's language extensions are; the [guide](docs/GUIDE.md#language-packs) says how to get and make them.

- **A script installs them**: `scripts/language-pack.sh java csharp zig svelte` builds the grammars the extensions name and puts the packs in place. Those four bring ten languages, Gradle and C#'s project files among them. Run again, it updates them.
- **A pack gives a language** its colors, the languages embedded in it (TypeScript and CSS in Svelte), its comment marks and its name in Markdown code blocks and snippets. Its grammar is WebAssembly, compiled when the first file needs it.
- **Language servers for packs**: for Java, C#, Zig and Svelte lighted knows the usual server (`jdtls`, `csharp-ls`, `zls`, `svelteserver`) and starts it if it is installed.
- **Another language server, or none**: the table `[servers]` in the settings names the server of any language, with its arguments. Saving applies it: the old server is stopped, and the new one gets the documents that are open.
- **What is wrong with a pack** is said in the status bar, and the other packs are read all the same.
- **The Mac app may make machine code**: the grammars are compiled when they are needed, which the signed app is now allowed to do (`com.apple.security.cs.allow-unsigned-executable-memory`). Without it, the app was ended at once by macOS when it opened a file of a pack.
- Building lighted needs CMake as well. The download is larger, by about 3 MB: the WebAssembly runtime that runs the grammars.

And a fix:

- **Ctrl+, with the settings file open** no longer writes behind its tab: the settings it did not have yet were added to the file on disk, and saving the tab was then refused as overwriting another program's change.

## 0.13.1

No new features: two fixes. Every command is now tested in the whole app, with keys and clicks as you make them (#105 to #117), which is how both were found.

- **A keymap or snippets file that is not JSON changes nothing**: saved with a bracket missing, it took all of your own keys, or snippets, away until the next good save. An empty keymap file is one without keys of your own, not a mistake.
- **Renaming a folder in the file tree no longer opens an empty tab** beside the documents that are open.

## 0.13.0

No new features: the first release of the stabilizing milestone. The whole of the code was read through for what loses work, what makes the window wait for something outside it, and what crashes; this is what was found and fixed (#102), each fix with a test where one can be written.

Work that was lost or damaged:

- **Two windows no longer overwrite each other's documents without a file**: they were kept in the session file, which all windows share and each wrote whole. They are now kept one by one, as unsaved changes are, and a session written by an older version is moved over at the first start. The cursor and scroll position of such a document are not kept.
- **Escape and the numpad's Enter no longer type into the document**: Escape with nothing to close inserted an invisible character and marked the tab as changed; the numpad's Enter a line break that was none.
- **A shortcut no longer answers the question about unsaved changes**: after a mistaken Ctrl+W, the next Ctrl+D or Ctrl+N discarded the changes. Only a key pressed alone answers.
- **Backspace after typing no longer asks to delete the file**: a click on a file in the tree leaves the keyboard with the tree, and what is typed goes to the document all the same; the next Backspace asked whether to delete the file, and Enter moved it to the trash. Typing now takes the keyboard to the document.
- **A save looks at the file first**: if another program changed it and lighted was not told (a network drive, a file reached through a link, too many folders to watch), the file is not saved that time, and the status bar says that saving again overwrites the change.
- **A save that cannot be written leaves the file as it was**: on a full disk the file was emptied first.
- **A save keeps what is attached to the file**: its group, its extended attributes (the Finder's tags, the mark of a downloaded file) and its access list. A file that may not be written is no longer replaced by a new one that may.
- **A language server's changes at one place keep their order**, in a rename, a code action and formatting; and a change a server asks for after the text was edited is refused rather than made in the wrong place.
- **Format Document keeps the spaces in text that is not JSON**: `{"a": hello world}` became `helloworld`, at every save with `format_on_save`.
- **A proposed change to several files is made whole or not at all**: one that could not be written left those before it changed, and the agent was told that nothing had changed.
- **A settings file that is not TOML changes nothing**: saved with a quote missing, it put every setting back to its default until the next save.
- **A file named on the command line is renamed and deleted with its tab**: after `lighted src/main.rs`, renaming the file in the tree left the tab, whose next save made the old file again. A file can also be renamed to its own name in other capitals.
- **`lighted FOLDER FILE` no longer opens a folder a second time**: the window that has the folder comes to the front and shows the file.
- **A crashed lighted's unsaved changes survive its process number being given out again**: the next lighted with that number took them for its own and wrote over them.
- **A file whose name is not Unicode text is not opened** (Linux): it was saved under another name. Such a folder no longer empties the list of recent folders.
- **Tabs that do not fit can be reached**: the tab bar moves so that the tab showing is in view, with a bit of its neighbours. A click on the visible end of a tab that is cut off shows it; it closed it.

The window not answering:

- **A language server that hangs no longer freezes the window**: what lighted tells a server is written by a thread, and a server is started on one (a slow one held the window for up to ten seconds at a click on a tab). One message a server garbles no longer ends everything it says afterwards.
- **A paste into a program that is not reading no longer freezes the window**, and a program that writes without end (`yes`) leaves the window drawing and Ctrl+C working.
- **Typing no longer waits for git**: every word motion, Home, End, paste and undo started two git programs for the change marks in the gutter. git is asked on a thread, and only when the file or the repository changed. The source-control list no longer waits for `git status` at every change of a file, and Commit and Switch Branch no longer hold the window while a hook runs.
- **Open Folder no longer waits for the other windows** (up to three seconds for each that was busy; 0.12.8 had fixed only the window asking itself).
- **Go to File and Find in Files open at once**, and list or read the project's files meanwhile.
- **A startup file can no longer keep the Mac app from opening**: one that leaves a program running held lighted before its window was made, at every start.
- **A named pipe, a device or a file of more than 1 GB is not opened**: a click on a pipe in the file tree was the window's last.
- **A proposed change of thousands of lines no longer takes gigabytes of memory**: past 2000 lines that differ, it shows as one block removed and one added.

Crashes:

- **The command palette no longer crashes when its input wraps**: 75 characters selected and Ctrl+Shift+F, or a long commit message and Home.
- **Toggle Comment no longer crashes** on lines indented with spaces of different kinds.
- **Many different characters at many sizes no longer crash**: the store of drawn characters filled up, soonest with Chinese, Japanese or Korean text and zooming, and was never emptied.
- **A window wider or taller than 8192 pixels**, across several large screens, no longer crashes; nor does dragging the minimap of a tab that has closed.
- **A lost graphics device no longer crashes** (a driver updated, a remote session): lighted stops drawing and says so in the window's title, so that what is open can still be saved. It has to be started again.

Agents and the terminal:

- **`run_in_terminal` answers after "run it, and every command"**: the command ran, but the agent was told the user had not decided, and would run it again.
- **The question whether to run a command shows all of the command**: it showed six lines and ran the rest unseen. A command that does not fit the window can only be refused; one of more than 1000 characters, or with control characters in it, is not asked about.
- **Pasted text cannot run itself in the terminal**: text made for it could end the paste and have its remainder taken as typed.
- **Text copied in the terminal is no longer garbled** on a Mac started from the Finder or the Dock: `┌─┐` was pasted as `‚îå‚îÄ‚îê`, because the shell was not told that text is UTF-8.

git:

- **Files with a space or an accent in their name show their state** in the file tree, and their own name in the source-control list.
- **Staging `pages/[id].tsx` stages that file**, not every file the name matches as a pattern.
- **The change marks show with another diff program set up** (difftastic): they were missing.

And:

- **The file tree's button is no longer in the window's corner**: in a window that fills the screen it could not be clicked. The two buttons at the status bar's left start a button's width in.

## 0.12.10

- **Ctrl+Shift+N no longer types an n** (on Windows): the new window opened, but the old one also typed `n` into its active tab; Ctrl+Shift+O and then Esc typed a character the same way. When a window gets the focus back, Windows reports the keys still held down as pressed again, the letter before Ctrl and Shift, so it arrived as typing. Those made-up presses are ignored now.

## 0.12.9

- **The Markdown preview no longer cuts its lines off**: a preview has no minimap, and its lines were laid out into that room, but drawn only up to where a minimap would begin. The end of each long line was missing, by the minimap's width. Each view's text is now cut where its own margin is, also for the lines stuck at the top.
- **A window without a folder shows no folder**: started without arguments, or by New Window, its file tree says that no folder is open until one is chosen, instead of showing the folder lighted was started in, which from the Dock or Explorer is the system's root folder or a drive. Go to File and Find in Files ask for a folder first (they listed and searched the whole disk); a new terminal starts in the home folder.
- **The terminals follow the folder**: opening another folder replaces each terminal whose shell waits at its prompt outside it with one in the folder, in the same tab; a shell in the folder or below it stays. One running a program (Claude Code, a server, an editor) is kept, and the status bar says so. Where a shell has gone with `cd` is known on the Mac and on Linux; on Windows, where it started counts. A terminal that a folder's session opens again starts in that folder, not in the one left.

## 0.12.8

- **Opening a folder no longer freezes the window for 3 seconds** (since 0.12.5): to find out whether another window has the folder, a window asked every running lighted, itself too, and waited for its own answer, which only it could give once done waiting. It leaves itself out now. Open Folder and the recent folders open at once again, on every system; macOS wrote hang reports of it.
- **New Window** (Ctrl+Shift+N, Cmd+Shift+N on a Mac; in the File menu): another lighted, which lists the folders opened before to open one, as a start without arguments does. The documents without a file stay in the window that has them. From the command line: `lighted --new-window`.
- **The terminal's button is no longer in the window's corner**: it is left of the branch name in the status bar now, and at least a little away from the corner where there is no branch. In a Mac's full screen the corner is the Dock's and the hot corner's, and the button was hard to click.
- **Folds are easier to see and to open**: the line numbers of a folded line and of the line after what it hides are marked with a band, and a click on either opens the fold.
- **The Mac's menu bar shows the function keys** of commands that have no Cmd key: Fold F9, Unfold ⌥F9, Go to Definition F12, Rename Symbol F2 and so on. While the terminal has the keyboard such a key still goes to the program in it, and in the file tree F2 still renames.

## 0.12.7

- **A front page for users**: the README now says what lighted is, how to install it on each system, the first steps, the main keys and how to connect a coding agent. Everything lighted does, every key and setting, is in a guide of its own, [docs/GUIDE.md](docs/GUIDE.md), with a heading per part so it can be linked to; the languages and their servers, and where themes come from, are in it too. Building, releasing and the design notes are in [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md). The packages (the Linux archive, the Mac app, the Windows zip) bring the guide along.

## 0.12.6

- **Monitors of different scales on Windows** (tried with 125% and 150%): moving the window to a monitor of another scale lays it out anew as a zoom does, now also the sidebar's width (which may no longer fit) and the command palette. Text, menus, the file tree, the terminal and the mouse are right on either monitor; the window's size is kept in logical pixels, so it comes back the same size on either.

## 0.12.5

- **A folder is open in one window**: opening a folder that another lighted window has open (`lighted DIR`, Open Folder, a recent folder) brings that window to the front instead of opening the folder a second time. Two windows on one folder wrote over each other's session and kept unsaved changes, and an agent working in the folder found only one of them. Windows are found as agents find them, through their MCP sockets, with links resolved; a window of a version before 0.12.5 does not come forward, and the folder opens as before.

## 0.12.4

- **The file tree does not wait for git**: it is listed at once, and its colors (and the branch in the status bar) come when git has answered, from a thread of its own. Asking git takes three programs started, on Windows each about a tenth of a second, at the start and whenever the repository changes; the window showed that much later, and froze that long when a commit or a switch of branches was made outside lighted. Until git answers, a folder shown before keeps the colors it had.
- **lighted's own title bar on Linux too, by default** (`custom_title_bar`), as on Windows and the Mac: the menus in it, and the window's buttons where the desktop puts them. On KDE and other desktops with a title bar of their own, `custom_title_bar = false` brings theirs back.

## 0.12.3

- **Closing lighted no longer hangs on Linux** when a graphics driver's own clean-up at exit does: lighted now ends past the libraries' clean-up, once its own is done. Qualcomm's driver under WSL (Windows on Snapdragon) waited forever in it, after the window had closed.
- **The terminal's cursor is on its cell again**: a character from a fallback font (`❯`, the prompt of Claude Code and of many shells, is not in Fira Code) is as wide as that font says, and pushed the rest of its row sideways, so that the cursor sat on the last character typed. Each character is now put on its cell.
- **A file dropped on the window**: on the terminal (while it has the keyboard) its path is typed there, quoted where needed, as other terminals do; Claude Code takes a picture's path for the picture. Elsewhere the file opens in a tab.
- **A picture pasted into the terminal** (a screenshot copied from the Snipping Tool) is saved as a PNG file, in lighted's folder only the user can read, and its path is pasted. On Windows **Ctrl+V pastes** in the terminal too, as in Windows Terminal.
- **The window shows sooner**, on Windows 1.9 s after starting became 1.1 s: started on a folder, the file tree is made once, not first for where lighted was started and then again for the folder (git is asked three times for each), and DirectX 12 is asked for alone, without the Vulkan and OpenGL drivers being loaded as well.

## 0.12.2

- **Ctrl+Alt shortcuts work on Windows**: Ctrl+Alt+O (Open Recent Folder) and Ctrl+Alt+S (Save All) did nothing there, because Windows takes Ctrl+Alt as AltGr and most layouts put nothing on AltGr with O or S.

## 0.12.1

- **The oldest systems supported**, written down in the README and checked: Linux with glibc 2.35 (Ubuntu 22.04), macOS 11, and **Windows 10 version 1809**, not 1803 as said before: the terminal needs Windows' pseudo-console, which came with 1809.

## 0.12.0

Not losing work, and large files: what 0.11.1 to 0.11.4 brought (see each below).

- **Large files open quickly**: a file over 4 MB opens without syntax colors or a language server; a 20 MB Rust file took about 3 s and well over a gigabyte, now a tenth of a second (0.11.1).
- **Unsaved changes survive a crash**, a power cut or a killed lighted: backed up a few seconds after they are made, and back at the next start. **Saving cannot leave a file half written** (0.11.2).
- **Each folder keeps its tabs**, and starting without arguments lists the folders opened before (0.11.2).
- **Quitting keeps unsaved changes** (hot exit): Ctrl+Q and moving to another folder no longer ask; the changes come back with their folder (0.11.2).
- **A file with a line over 4 MB opens at once**, read-only with that line in pieces, until Format Document makes it editable (0.11.3).
- **What 1.0 will keep**, written down in the README's *Compatibility* section (0.11.4).

## 0.11.4

- **What 1.0 will keep**, written down in the README's new *Compatibility* section: from 1.0 on, an update within 1.x keeps the settings, the keymap file and its command names, the snippets file, where these files are and the environment variables naming them, the command line, the MCP tools' names and parameters, and what is read of Zed's themes and queries. Not promised: the session and the backups, which lighted moves over itself, the default key bindings, the look and wording, and the Alt+S channel, an experiment.

## 0.11.3

- **A file with a line over 4 MB opens at once**, read-only, with that line shown broken into pieces of 10 kB; the status bar says so. 20 MB of JSON on one line took 5 s and 5 GB to show, as the text layout lays out a line whole; it now opens in a tenth of a second. Format Document (JSON, YAML, TOML) makes it an ordinary editable document, which saving writes formatted (half a second for those 20 MB). The pieces are never saved; a reload from disk shows the file broken up or not, as its lines now need.

## 0.11.2

- **Unsaved changes survive a crash**, a power cut or a killed lighted. A few seconds after a document changes, its unsaved text is copied to `backup/` in lighted's config folder; the copy goes once the changes are saved or dropped, and when lighted quits normally. The next start opens what was left with the unsaved changes back, as one step that Ctrl+Z undoes, and the status bar says so (and if the file changed on disk since). A second lighted window leaves a running one's backups alone. Until now unsaved changes to files were lost, and documents without a file were kept only by the session, written every 30 s, and only when a folder was open.
- **Saving cannot leave a file half written**: it is written to a temporary file beside it, flushed to the disk and renamed over it, keeping its permissions and writing through a symbolic link. A crash or a power cut in the middle left the file cut off or empty. Files with several names (hard links), owned by someone else, or in a folder where no file can be made are written in place, as before. The session and the list of recent folders are written whole too.
- The session is written within seconds of a change to a document without a file, not only every 30 s.
- **Each folder keeps its tabs**, and **starting without arguments lists the folders opened before**, to pick one: Enter opens it with its tabs as they were (in their panes, at their places, with the terminal if it was open), Escape starts without one. Opening a folder in any other way (Open Recent Folder, Open Folder, `lighted DIR`) brings its tabs back too. Until now there was one session, which a start without arguments opened: the last folder's. At the first start it becomes that folder's session. Documents without a file belong to the window, and are back at every start without arguments, as before.
- **Quitting keeps unsaved changes** (hot exit): Ctrl+Q no longer asks about unsaved changes to files. They are kept for the folder that was open, and come back with its files when it is opened again, as one step that Ctrl+Z undoes. Moving on to another folder keeps them the same way, and takes documents without a file along, so it does not ask either. If the changes cannot be written, nothing closes. `hot_exit = false` asks as before.

## 0.11.1

- **Large files open quickly**: a file over 4 MB is shown without syntax colors and is not given to a language server, and the status bar says so. A file that grows past 4 MB on disk, or shrinks below it, follows when it is reloaded. Coloring costs about 0.2 s and 100 MB of memory for each megabyte of code: a 20 MB Rust file took about 3 s and well over a gigabyte to open, and now takes a tenth of a second and 400 MB. A 200 MB log opens in under a second.
- The file named on the command line is laid out once, after the settings are read. A font or theme in the settings laid it out a second time, which for a 200 MB log took 2.9 GB of memory instead of 1.7 GB.

## 0.11.0

- **YAML and TOML formatted by lighted itself**, like JSON: Format Document (Ctrl+Shift+I), Format Selection, `format_on_save` and the agents' `format_document`. YAML with pretty_yaml, indented by the document's indentation in spaces; TOML with taplo, as `taplo fmt` does it. What strings say and the comments stay; text that does not parse is left alone, and the status bar names the line.

With this release also what 0.10.4 to 0.10.9 brought (see each below):

- Large files on one line, such as a megabyte of JSON, open in well under a second (0.10.4) and take typing at about a tenth of a second a keystroke (0.10.8).
- JSON formatted by lighted itself, and **Format Selection** (0.10.5).
- Stress tests of unusual and large text in CI (0.10.6).
- **Next / Previous Change** on Ctrl+↓ / ↑ (Linux, Windows), and Tab / Shift+Tab in a tab of changes (0.10.7).
- Nerd Font icons in the terminal without a Nerd Font installed (0.10.9).

## 0.10.9

- **Nerd Font icons in the terminal** without installing a Nerd Font: the icons that prompts, `eza` and status lines draw with now come with the app (Nerd Fonts' Symbols Nerd Font Mono) and show whatever the terminal's font is. Setting `terminal_font_family` to a Nerd Font is no longer needed for them.

## 0.10.8

- **Typing in a very long line** is quick: in a 1 MB JSON file on one line a keystroke took about 0.6 s, now about 0.1 s. Words shaped before are reused rather than shaped again, an edit re-colors only the part of the line around it, and two slow steps of laying out a line are skipped where they change nothing (for text with no right-to-left characters, and for punctuation pairs already looked at). Opening such files is quicker too.

## 0.10.7

- **Go to Next / Previous Change** is **Ctrl+↓ / ↑** on Linux and Windows. Ctrl+Alt+↓ / ↑ never reached lighted under GNOME, which switches workspaces with them, and on Windows Ctrl+Alt is AltGr. Alt+F3 / Alt+Shift+F3 still work; on a Mac it stays Ctrl+Option+↓ / ↑.
- In a tab of changes, **Tab / Shift+Tab** go to the next / previous change too.

## 0.10.6

- **Stress tests** (`src/stress.rs`, run by CI in release on x86_64 Linux): one-line JSON and JavaScript of a megabyte, 300,000 lines, a line of emoji, right-to-left and combining characters, brackets nested 5,000 deep, odd line breaks, and bytes of every kind for decoding. They check that the editor's work on such text finishes, and that twice the text takes not much more than twice as long, which would have caught the slow opening fixed in 0.10.4.
- Formatting JSON with a string that has no closing quote keeps what followed it on the next line on a line of its own; formatting twice gave two different results.

## 0.10.5

- **JSON is formatted** (Ctrl+Shift+I, or on save with `format_on_save`) by lighted itself, since it has no language server: one member or element to a line, indented with the document's indentation. Only the space between values changes: numbers, strings, the order of keys, comments and trailing commas (`.jsonc`) stay as they are, and JSON that is not valid is laid out as far as its brackets go. A 1 MB file on one line becomes 55,000 lines in a blink. An agent's `format_document` gets the same for JSON files.
- **Format Selection** (Edit menu and palette; `format-selection` for the keymap) formats only the selected text: JSON by lighted, with the lines after the first indented like the line the selection starts on; other languages by the language server, if it formats parts of files.

## 0.10.4

- A file with a very long line opens quickly: a 1 MB JSON file on one line (a CycloneDX SBOM) took 6–7 s before its window answered, and now takes under a second. Laying out a line looked at all of its colors for each word in it, so the time grew with the square of the line's length. The fix is in the text layout library, cosmic-text, which lighted carries a patched copy of (`vendor/cosmic-text`) until a release of it has the fix.

## 0.10.3

- A program that writes to the **terminal** in many small pieces (an agent's spinner, a progress bar) no longer takes a whole core and freezes the window: the screen is shown at most 60 times a second, and only the rows that changed are laid out anew. A loop printing 100 times a second took 100% of a core and made the window unresponsive; it now takes about 16%.
- Nothing is drawn while the window cannot be seen (covered, minimized, the screen locked or asleep); it is brought up to date when it shows again. Coming back to the Mac after a while could freeze lighted for up to 20 s, while macOS took back the GPU memory it had kept drawing with.

## 0.10.2

- **Open Recent Folder…** (Ctrl+Alt+O, on a Mac Cmd+Option+O; also in the File menu and the palette) lists the last 20 folders opened, most recent first; type to narrow them down, Enter opens one. They are kept in `recent_folders.json` in lighted's config folder.
- What is typed in the **palette** is edited as in a text field: ←/→, Home/End, by word with Ctrl+←/→ (Option on a Mac), Shift with any of them selects, Ctrl+A (Cmd+A) selects all, Ctrl+Backspace/Delete deletes a word, and cut, copy and paste work. On a Mac also Cmd+←/→, Cmd+Backspace and the Emacs keys of its text fields (Ctrl+A/E, Ctrl+B/F, Ctrl+H/D, Ctrl+K). Until now only typing at the end and Backspace worked.
- **Rename…** starts with the name before its extension selected, so typing replaces it and keeps the extension; renaming a symbol starts with the whole name selected.
- The **terminal's tabs** are as tall as the documents' and wider; the showing one is lit and has a gray line along its top. The active document tab has that line too, also with a single pane.
- The Windows downloads are still not signed: the SignPath Foundation declined the project, and the README and the release notes no longer say they will sign them.

## 0.10.1

- With no `theme` set, lighted's built-in colors are used. Until now the first theme file found was, whichever sorted first in the themes folder or Zed's extensions, so a theme file put there (or a Zed theme installed) changed the colors unasked. Theme files are used when named in the `theme` setting or `LIGHTED_THEME`.

## 0.10.0

- **Windows** (x64 and ARM64), the milestone's three steps:
  - lighted builds, runs and is tested on Windows: settings in `%APPDATA%\lighted`, the MCP sockets in `%LOCALAPPDATA%\lighted`, Zed's themes and queries from `%LOCALAPPDATA%\Zed`; the terminal runs PowerShell (in ConPTY), and an agent's `run_in_terminal` too. AltGr types its characters unless the key is bound. CI builds, lints and tests on Windows as well.
  - The title bar is lighted's own, with the menus in it, as Windows apps have it, and the system's shadow, border and rounded corners (`custom_title_bar = false` gives the system's back).
  - lighted.exe is a windowed program: no console window opens with it. Started from a terminal, it still writes there (`--version`, `--help`, what goes wrong).
  - Language servers npm installs as `.cmd` scripts (`typescript-language-server`, `pyright-langserver` …) are found and start; git and the servers open no console windows.
  - lighted's icon is in lighted.exe, for Explorer, the taskbar and the Start menu.
  - An **installer** (MSI) and a **zip**, for x64 and ARM64, on the releases page. The MSI installs for you alone, without administrator rights, in `%LOCALAPPDATA%\Programs\lighted`: in the Start menu, on your PATH (`lighted .` in a new terminal), in Explorer's "Open with" for text files and as "Open in lighted" on folders, without taking over any file type. Not signed yet: Windows asks before running it.
- **Pictures, PDFs and other files**: a file that is not text opens for what it is, read-only. Pictures (PNG, JPEG, GIF, WebP, BMP, ICO) fit the pane, on a checkerboard where they are transparent; PDFs show their pages one under the other, drawn as sharp as they are shown. **+ - 0 1** and Ctrl+wheel zoom; the wheel and the usual keys scroll. The status bar says what it is, its size and the zoom (and for a PDF the page). Anything else is a hex dump of its first MB. A file changed on disk is shown anew.
- **Ctrl+Shift+V** in an SVG file shows its picture beside it, following the text as it is edited.
- Files keep their **line breaks** and **encoding**: one with Windows' `\r\n` is saved with them (it was saved with `\n`, which changed every line), a byte-order mark stays, and a file in UTF-16 or Windows-1252 opens as text and is saved in it (it opened as a hex dump). A character the file's encoding cannot hold is refused when saving, and the file is left as it was. The status bar says when a file is not UTF-8 with `\n` ("Windows-1252 · CRLF"). The same goes for files an agent changes that are not open; an agent's change across lines to a file with `\r\n` did not fit at all.
- A language server that exits at once (rustup's `rust-analyzer` without its component) no longer holds up the window for 10 s, and is not started again for each file opened.
- The file tree opens and closes folders without waiting for git each time.
- The built-in theme is a warm dark palette of lighted's own.

## 0.9.1

- On a Mac, a dead key's accent shows underlined at the cursor until the letter that takes it is typed (in the palette and the find bar, in their input), and the system's pop-ups (the accent menu of a held key, the emoji picker) open at the cursor.
- On a Mac, Unfold is **Option+F9** instead of Shift+F9, which the system uses to show and hide the Metal Performance HUD.
- When a file's language server is not installed, the status bar says so, tinted, each time such a file becomes the active one, with how to install it: "Python needs pyright-langserver: npm install -g pyright (click to copy)"; a click copies the command. It was only printed on stderr, unseen when lighted is started from the Dock. Once installed, the server starts when lighted's window comes back to the front or a file of that language is opened; until now it took a restart.

## 0.9.0

- On a Mac, accents typed with a dead key work: ^ then e is ê, ¨ then u is ü, Option+n then n is ñ, in the document, the find bar, the palette and the terminal. lighted lets the Mac's input methods put them together (IME), which also lets input methods for other scripts type. An accent followed by a key it does not combine with gives the accent and then does what the key does (^ then Backspace leaves nothing, ^ then Enter a ^ and a new line).
- **Ctrl+M** (Linux and Mac) goes to the matching bracket, or, away from brackets, to the opening bracket of the pair around the cursor; pressing again comes back. On a Mac, Ctrl+Shift+M selects to it. In the Go menu and the palette as *Go to Matching Bracket* (`goto-bracket`).
- The bracket marked next to the cursor is now the one Ctrl+M goes from: between two pairs, `)|(`, the pair the cursor is just outside of, the one before it.
- **Expand Selection** (Ctrl+Shift+↑; on a Mac Ctrl+Shift+→) grows the selection to the next larger piece of syntax: a word, what is between brackets, the brackets too, a call, a statement, a block, a function. **Shrink Selection** (Ctrl+Shift+↓; Ctrl+Shift+←) goes back step by step. In the Edit menu and the palette (`expand-selection`, `shrink-selection`).
- **Indent guides**: a thin line at each level of indentation, through blank lines to the end of the block; the guide of the cursor's block is brighter. In the theme's colors (`editor.indent_guide`, `editor.indent_guide_active`) where it has them. The setting `indent_guides` turns them off.
- **Files from the file tree**: New File…, New Folder…, Rename… (F2; on a Mac also Enter, as in the Finder, where Cmd+↓ then opens) and Delete… (Delete or Backspace) for the selected entry, or the active document's file; also in the File menu and the palette. Names are typed in the palette, relative to the folder (`a/b.rs` creates folders on the way, `name/` is a folder, a `/` in a new name moves). Deleting asks first and moves to the system's trash. Open documents follow a rename; tabs of deleted files close unless they have unsaved changes.
- **Minimap**: the whole document, small and in its colors, at the right edge of each pane wide enough for it, with a box over what is on screen; a click or a drag there scrolls. The setting `minimap` turns it off.
- In a tab of changes (Ctrl+Shift+D), Go to Next / Previous Change goes from one block of added or removed lines to the next; it said there were no changes. Both also have **Ctrl+Alt+↓ / ↑** (on a Mac Ctrl+Option+↓ / ↑), besides Alt+F3 / Alt+Shift+F3, which on a Mac's keyboard needs Fn. The status bar there says which change the cursor is in ("Change 2 of 5") and those keys.

## 0.8.2

- macOS, step 3: the menus are in the Mac's menu bar, with the shortcuts that have Cmd. A **lighted** menu in front (About, Settings, Keymap, Services, Hide, Hide Others, Show All, Quit) and a **Window** menu behind (Minimize, Zoom, Full Screen, Bring All to Front). Cmd+H hides lighted and Cmd+M minimizes it again. A shortcut chosen from the menu does what the key does in the window: nothing while lighted asks about unsaved changes, and in the terminal Cmd+C and Cmd+V copy and paste.
- On a Mac the window keeps its own buttons, under a transparent title bar over lighted's top strip (as high as the Mac's title bar); the title bar's text and buttons are drawn for a dark or a light theme, whichever the theme is. The empty part of the strip moves the window, and a double click zooms it. The menus are also in that strip, next to the Mac's buttons, and lighted draws the title: `custom_title_bar` is on by default on a Mac. Set to `false`, the menus are only in the menu bar and the strip is empty.
- A keymap reload rebuilds the Mac's menu bar with the new shortcuts.
- macOS, step 4: `lighted.app` for Apple Silicon, with its icon, as a zip on the releases page (`scripts/package-macos.sh`, a macOS job in the release workflow). It is signed with a Developer ID and notarized, so it opens without a Gatekeeper warning. The README says how to install it and start it from a terminal.

## 0.8.1

- macOS, step 2: the Mac's keys. Cmd where Linux has Ctrl (Cmd+S, Cmd+C, Cmd+P, Cmd+Shift+P …), Option as Alt, and the Mac's own keys where it has them: Option+arrows by word, Cmd+arrows to the line's and the document's ends, Option/Cmd+Backspace, Cmd+G, Cmd+Option+F, Cmd+click for a definition. Ctrl stays for completion (Ctrl+Space), the terminal (Ctrl+\`) and the shell. The README's "On a Mac" lists them all.
- Option shortcuts go by the key, not by the character the layout puts on Option with it; any other Option combination types its character, in the editor, the palette and the terminal (where Option+7 is | on a Swiss layout, say).
- In the terminal on a Mac, Cmd+C and Cmd+V copy and paste, and the other Cmd keys are the editor's.
- A keymap file can name `cmd-` keys (Cmd on a Mac, Super elsewhere), and on a Mac menus show keys as ⌘ ⌥ ⇧ ⌃. The status bar's hints (Alt+A, Alt+R, Ctrl+Z …) show the keys actually bound.
- Cmd+Q asks about unsaved changes: winit's own Mac menu, whose Quit ended lighted at once, is gone (the Mac's menu bar comes in step 3).
- Text and everything else are drawn at the display's scale: on a Retina (or other HiDPI) screen they were half the size they should be. Moving the window to a screen of another scale redraws it at that one.
- New commands: `line-start`, `line-end`, `delete-to-line-start`.
- Everywhere: Shift with a word or document motion that has no binding of its own selects (Ctrl+Shift+← selects a word on Linux, which did nothing before).

## 0.8.0

- macOS, step 1: lighted builds and runs on a Mac (Apple Silicon), built from source for now. What asked Linux directly is in one place (`src/platform.rs`):
  - The MCP sockets go in the user's own temporary folder (`/var/folders/…/T/lighted`) when `XDG_RUNTIME_DIR` is not set, as on a Mac.
  - The terminal's login shell comes from the system's user database rather than `/etc/passwd`, and a tab's program name from libproc rather than `/proc`.
  - Zed's themes and queries are looked for in `~/Library/Application Support/Zed/extensions`.
  - Started from the Dock or Finder, lighted takes the PATH from your login shell, so that language servers in `~/.cargo/bin` or `/opt/homebrew/bin` are found.
- CI also builds, lints and tests on macOS.

## 0.7.9

- Planned: a macOS milestone in MILESTONES.md (Apple Silicon): what has to change for lighted to run on a Mac, in four steps, and what Windows would add after it.

## 0.7.8

- Clicks inside terminal programs: a program that asks for the mouse (htop, Neovim, lazygit, fzf, tmux, Midnight Commander …) gets the presses, drags and releases of all three buttons, with Ctrl and Alt, in the encoding it asked for. Shift+drag still selects text, and so does a click while earlier output is scrolled back to.
- Copy on select: text selected in the terminal goes to the clipboard as soon as the mouse button is released (`terminal_copy_on_select`, on by default).

## 0.7.7

- Themes by their variants: a theme file holds several (Ayu Dark, Ayu Light, Ayu Mirage), and `theme = "ayu light"` picks one by its name. Part of a file's name still means that file's first variant.
- A themes folder of lighted's own, `~/.config/lighted/themes/`: any Zed theme file put there is found, without Zed installed. Zed's built-in themes (Ayu, One, Gruvbox) are in Zed's repository under `assets/themes`.

## 0.7.6

- The settings file is TOML: `settings.toml`, with a comment on each setting saying what it does, its range and its default. `zoom` is in percent now, like `terminal_font_size` and the status bar (`zoom = 120`). A setting that is not set is there commented out, with an example. Zooming and toggling word wrap change only their value in the file: your comments and order stay.
- What is wrong in the settings file is marked as you type, like a language server's diagnostics: a value of the wrong kind or out of range ("zoom must be a percentage from 50 to 300"), a theme or font that is not there, broken TOML, and as a warning an unknown setting, with the one you may have meant. They are in the Problems list too. Saving still applies whatever is right; the status bar names each problem with its line.
- At the first start, an existing `settings.json` moves over to `settings.toml` with its values; the old file is kept as `settings.json.old`.

## 0.7.5

- An opt-in title bar of lighted's own, on Linux: `"custom_title_bar": true` in the settings (read when lighted starts) puts the menus in the title bar, with the window's buttons where the desktop has them (GNOME's button layout), the window's title in the middle and the version before the buttons. Drag the bar to move the window, double-click it to maximize, right-click it for the window menu; the window's edges and corners resize it.
- The version in the menu bar is shorter: `v0.7.5`.

## 0.7.4

- An agent's `apply_code_action` works for actions that only run a command of the language server's own: the command runs, and the changes it asks for are shown for review like any proposal, instead of being refused.

## 0.7.3

- A review tab follows its file: when you edit the file (or it changes on disk) while a proposed change waits, the diff shows the change applied to the text as it is now. If the change no longer fits, the status line says so at once, rather than when you try to accept it.

## 0.7.2

- **Alt+R** rejects an agent's proposed change with a reason you type, and the agent is told it ("the user rejected it: …"). Also in the Git menu and the palette.

## 0.7.1

- Select text in the terminal: drag, double-click a word or a path, triple-click a row; **Ctrl+Shift+C** copies it.
- An agent learns what is selected in the terminal: `editor_state` and `lighted --context` (the prompt hook) include it, and Alt+S from the terminal sends it instead of the document's selection.

## 0.7.0

- The terminal panel has tabs: one per terminal, named after the program running in it. **Ctrl+Shift+`** or `+` opens another, **Alt+PageDown** / **Alt+PageUp** or a click switches, `×` closes one.
- An agent's commands (`run_in_terminal`) run in a terminal of their own, the `agent:` tab, so an agent running in your terminal no longer blocks them. The tab shows when a command starts, unless you are typing in another terminal: then it is marked ●.

## 0.6.3

- **Alt+S** ("Send Selection to Agent…") sends your selection, with its file and lines, and a note to a coding agent, as a message in its session. An experiment with Claude Code's channels (a research preview): Claude Code must be started with `--dangerously-load-development-channels server:lighted`. The status bar says when no agent is listening.
- Alt+S and Alt+A work while the terminal has the keyboard too, so they reach lighted when an agent runs in its terminal.
- `terminal_font_family` sets the terminal's font (a Nerd Font, say), and `terminal_font_size` sets the terminal's font size in percent of the documents' (at the same zoom): `80` is smaller, `120` larger.

## 0.6.2

- `lighted --context` prints what you have open in lighted (the active file and cursor, the selection, unsaved files, error counts, proposals and questions waiting) in a few lines. Run as a Claude Code `UserPromptSubmit` hook, it tells the agent with every prompt; the README shows how to set it up. It prints nothing when no window has the project open.

## 0.6.1

- An agent can run a command in the integrated terminal (MCP `run_in_terminal`), where you see it, in your shell. It asks first, like a question (Alt+A): run it, run every command an agent asks for until lighted closes, or refuse (a typed answer refuses, and is the reason it is given). It runs only on an empty prompt, and the agent gets its output and exit status; `command_status` follows one that runs long.

## 0.6.0

- An agent can ask you a question in the window (MCP `ask_user`). It waits in the status bar without taking the keyboard, and the window asks for your attention if it is behind others. Alt+A, or a click on the status line, opens it in the palette: pick one of the answers offered, or type your own. Esc leaves it for later. The agent gets the answer at once if it comes within 25 seconds, or later from `user_answer`.

## 0.5.1

- A custom title bar (opt-in, Linux) is planned in the milestones, and the MCP milestone shows what 0.4.0 and 0.5.0 built.

## 0.5.0

- An agent can have the language server rename a symbol (`rename_symbol`), format a file (`format_document`) or apply one of the fixes and rewrites it offers (`code_actions`, `apply_code_action`). The change is proposed for you to review, as `propose_change` does; nothing changes until you accept. `signature_help` gives the signature of the call at a place.
- A server's change is proposed as edits of the blocks it changes, with a little context, so you can still accept it after editing elsewhere in the file.
- An edit an agent proposes must fit its text in exactly one place: occurrences that overlap now count as more than one.

## 0.4.0

- An agent can propose a change for you to review (MCP `propose_change`). Each file's change opens in a review tab as a diff against the document as the editor holds it, unsaved changes included. Alt+Enter accepts it and Esc rejects it; closing its tabs rejects it too. An accepted change goes into the open document as one undo step (and is saved, if the document had no unsaved changes), or onto disk for a file that is not open. The agent learns your decision from `proposal_status`, which can wait for it.
- The menu bar shows lighted's version at its right end.
- The status bar has buttons: at its left end for the file tree (a small tree) and the source-control list (a branch), at its right end for the terminal (>_). Each is bright while what it shows is showing.

## 0.3.2

- The MCP milestone has a plan for what comes after 0.3.0: changes for you to review as a diff, the language servers' refactorings, questions asked in the window, commands run in the integrated terminal with your permission, and (if agents use it) telling the agent what changed.

## 0.3.1

- When an agent selects part of one line in the editor, it is told which line and columns ("line 323, columns 8–17 selected"), no longer "lines 323–323".

## 0.3.0

- Coding agents can see what the editor knows (MCP). `lighted --mcp` is the server an agent starts; it reaches the running window that has the agent's project open. Its tools show what you are looking at (the active file, cursor, selection and the lines in view), read documents with their unsaved changes, ask the language servers for diagnostics, hover, definitions, references and symbols, and read the integrated terminal's output. One more shows you a place: it opens the file there, or selects a range (Alt+- goes back). No tool changes any text. For Claude Code: `claude mcp add --scope user lighted -- lighted --mcp`.

## 0.2.5

- The milestones are brought up to date: what is done, and what is planned, with an MCP interface as a new milestone so a coding agent can see what the editor knows.

## 0.2.4

- Fixed: the editor could crash ("Buffer with 'glyphon vertices' label has been destroyed") while a dropdown, the command palette, a completion list or a hover popup was open. The popup text now has its own text renderer.

## 0.2.3

- The README opens with the icon and with what the editor is today.

## 0.2.2

- Releases: a tag makes one, with an archive for x86_64 and for aarch64 that holds the binary, the launcher, the icon and the licences, and a checksum beside each.
- This changelog.

## 0.2.1

- A launcher, an icon and a description for the desktop: the app shows in the menus and is offered for text files and folders.

## 0.2.0

- Fira Code comes with the app and is the default font, so it looks the same on every system and needs no font installed. `font_family` names another; `font_ligatures` turns ligatures on.
- The command line: `--help`, `--version`, several files, a folder, and `file:line:column`.
- Starting without a graphical session or a GPU driver is said in a line, with exit status 1.
- A file that cannot be read as text opens as a read-only note, not as a document that could be saved over it; a path that does not exist opens as a new file.
- The window has an app id, `io.github.bml303.lighted`.

## 0.1.0

The editor as it grew before releases were counted: GPU-drawn text, tree-sitter highlighting with Zed themes, language servers, split panes and tabs, a file tree, project-wide search, a command palette, git (markers, diffs, staging, commits, branches, blame), an integrated terminal, a Markdown preview, folding, snippets, sessions.
