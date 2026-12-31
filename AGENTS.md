# AGENTS.md

This file provides guidance to AI agents when working with code in this repository.

Commit each completed milestone after verification without waiting for a reminder. Keep unrelated changes out of the commit.

## Commands

```bash
./checks.sh         # Everything: format check, lints, Blood tests, Rust tests, preview pages, conversions
./checks.sh fix     # The same, after formatting and applying lint fixes
./convert.sh        # Converts every sample to every type, after `cargo build --release`
./bundle.sh         # Builds dist/AB+.app
gh workflow run build.yml   # Builds and signs it on GitHub, from main
(cd core && blood test)
cargo test --release
macos/window.sh out.png copy.png -- key:h drag:350,260,436,313   # A real window behind all others, while the Mac is in use
linux/run.sh cargo test --release -j 6                          # On Linux, in the container `abp-linux`
linux/run.sh cargo clippy --release --all-targets -j 6 -- -D warnings
linux/run.sh linux/web-check.sh                                 # What web pages may do on Linux, with a server that must hear nothing
linux/run.sh linux/window.sh target/linux/out.png samples/people.csv -- ctrl+comma   # A real window, after a build there
cargo clippy --target x86_64-pc-windows-msvc --all-targets -- -D warnings            # Windows, without a core
linux/run.sh linux/package.sh                                   # dist/*.deb and *.tar.gz, for the processor of the container
windows/build.sh                                                # abp.exe and viewcore.dll
windows/package.sh                                              # The same with register.ps1 as a ZIP file
```

Before finishing, run `./checks.sh fix`. The formatter and linters own all mechanical style rules. Fix the code; don't
disable rules. `git config core.hooksPath .githooks` turns on the pre-commit hook, once for each clone.

To see the app without a window, build with `--features tooling` and pass Rune's flags before `--`:

```bash
cargo run --release --features tooling -- --snap out.png --settle -- samples/people.csv
```

`--script steps.json --frames 200` clicks and types. Rows of the file tree have the file's full path as their key.

## Project Structure

- `core/`: the Blood library that reads files. `abi.blood` holds the C functions, `open.blood` recognises formats.
- `src/core.rs`: binds that library, which `build.rs` compiles.
- `src/main.rs`: `State`, which every window shares, and the menus.
- `src/window.rs`, `src/tabs.rs`, `src/pane.rs`: windows, tabs, and one open file.
- `src/launch.rs`: files and addresses from outside, and a second start, which hands its command line to the first one outside macOS.
- `src/drag.rs`, `src/drag.m`: a tab dragged out of the app, which other apps get as its files, and windows that macOS moves.
- `src/viewer.rs`: which viewers suit a file, and the `Body` trait for viewers that draw themselves.
- `src/archive.rs`, `src/code.rs`, `src/data.rs`, `src/logs.rs`, `src/picture.rs`, `src/pdf.rs`, `src/web.rs`, `src/office.rs`,
  `src/book.rs`, `src/notebook.rs`, `src/model.rs`, `src/font.rs`,
  `src/media.rs`, `src/repo.rs`: those viewers. `src/data/syntax.rs` writes a tree in the syntax of its file, `src/logs/parse.rs` finds times and levels.
  `src/view.rs` draws the rest.
- `src/html.rs`, `src/math.rs`: Markdown, code, terminal output and TeX as HTML for the web view. `src/web/find.js` searches in it.
- `src/git.rs`: runs `git` and keeps an eye on the repositories on screen. `src/git/ops.rs` changes them.
- `src/repo.rs` draws one, `src/repo/graph.rs` the lines of its history, `src/repo/act.rs` its buttons, menus and questions.
- `src/convert.rs`: what a file can become, the command line, and where new files go. `src/convert/`: `dialog.rs` is its window,
  `table.rs` writes tables, `tree.rs` data, `page.rs` documents (as blocks read from HTML), `paper.rs` picks what a document goes through,
  `film.rs` is sound and video, `webp.rs` and `pack.rs` are writers of our own, and `src/convert.m` is what macOS writes.
- `src/compare.rs`: two files or folders beside each other. `src/compare/diff.rs` finds what differs, on a worker, and
  `src/compare/folders.rs` does for folders: names and sizes first, and then it reads files of the same size while the list shows.
- `src/search.rs`: the search page, for text, names of files and repositories (`Part`), and how a result opens. `src/search/`: `run.rs` goes through a folder on several threads,
  `read.rs` gets the text of each format with its places, `matcher.rs` finds in it, `ignore.rs` reads `.gitignore`, and `command.rs` is
  `abp --search`.
- `src/edit.rs`: saving, and the questions before edits are lost. `src/edit/`: `file.rs` reads and writes files, `text.rs` edits text,
  `hex.rs` bytes, `grid.rs` cells, which `sheet.rs` holds, and `picture.rs` pictures. `pixels.rs` changes the pixels of a picture file.
- `src/edit/lines.rs`: paragraphs from recognized lines, for the highlighter. `details/words.m` finds the lines. PDFs ask in `pdf/work.rs` for
  pages with little text of their own, and the page of the picture editor sends `words` and gets `ab.lines` (`draw/source/writing.ts`).
- `src/edit/tools.rs`: the bar of tools that the editors of pictures and PDFs share, with its keys, colours, sizes and `tools/icons.rs`. It looks and works like the toolbar of drawz, whose crate it takes the icons, the order and the colours from. `tools/picker.rs` is what opens for the colour, and `tools/dropper.m` is the loupe of macOS.
- `src/edit/pdf.rs`: the PDF editor. `src/edit/pdf/`: `object.rs` and `file.rs` read PDFs, `draft.rs` holds the changes and writes them,
  `pages.rs`, `marks.rs` and `forms.rs` make them, and `font.rs` puts letters into the file. `canvas.rs`, `strip.rs` and `sign.rs` are what
  shows, `work.rs` draws pages on a thread, and `make.rs` makes PDFs from others and from pictures outside macOS.
- `src/pdf.rs`: showing PDFs. `src/pdf/apple.rs` has them in PDFKit's view, and `src/pdf/drawn.rs` draws them elsewhere with the crate `hayro`: `doc.rs` opens
  a file, `guard.rs` finds what would take too much memory, `words.rs` reads text and links, `draw.rs` makes pixels, `work.rs` has the threads and
  `view.rs` what the panel shows. Both have `make.rs` for conversions and searching.
- `src/model.rs`: showing 3D models. `src/model/apple.rs` has them in SceneKit (`model.m`), and `src/model/drawn.rs` draws them elsewhere:
  `read.rs` and `read/` have a reader for each type, `scene.rs` is what they make and how one process hands it to the other, `draw.rs` and
  `draw.wgsl` make pictures of it, `view.rs` is what the panel shows, and `write.rs` writes other types.
- `src/font.rs`: showing fonts. `src/font/apple.rs` uses CoreText (`font.m`), and `src/font/drawn.rs` is for elsewhere: `file.rs` reads what is
  in a font, `layout.rs` sets the sample's text, `view.rs` is what the panel shows, and `small.rs` makes small pictures.
- `src/draw/`: the page of the picture editor. `bun src/draw/build.mjs` builds `page/` from `source/` and a checkout of drawz, which
  `DRAWZ` names (now 0.8.0). Commit both. `Cargo.toml` has the crate of drawz too, without what draws, for the icons, the order of the tools and the maths of colours. Cargo doesn't need Bun. An unchanged `source/` gives the same `page/` again, so a difference comes from drawz.
- `src/edit/rich.rs`: the editor for Markdown as it looks. `src/edit/rich/`: `read.rs` makes blocks of a file (`tree.rs`) and knows the lines of each,
  `write.rs` puts the file together again, `line.rs` writes one line of text, `wire.rs` is the JSON of the page, and `tries.rs` makes random edits for tests.
- `src/rich/`: its page, made with ProseMirror. `bun src/rich/build.mjs` checks out the packages of `source/bun.lock` and builds `page/` from `source/`.
  Commit both. `tsc -p src/rich/source` checks the types.
- `src/details.rs`: the panel with the details of a file. `src/details/`: `system.rs` asks the file system, `photo.rs` reads EXIF, IPTC, XMP and
  colour profiles, `film.rs` tracks and tags, `document.rs` documents and fonts, `program.rs` Mach-O, ELF and PE, `sums.rs` checksums, and
  `words.rs` recognizes text (`words.m` on macOS). A new kind of file goes in `read`, which runs on a worker.
- `src/links.rs`: finds and opens links. `src/keys.rs`: shortcuts that both a menu and a tooltip name.
- `src/commands.rs`: every command, for the menu bar and the command menu (F1). A new command goes in `ALL`, and its number in `runs!`.
- `src/palette.rs`: the command menu: commands, files after a `-`, and help after a `?`. What was run is in `commands.txt` beside the settings, by name.
- `src/live.rs`: reads open files again when they change. `Body::reload` and `Body::resume` keep a viewer's state.
- `src/session.rs`: the tabs and windows that come back. `src/finder.rs`: finds files by their names.
- `src/side.rs`, `src/files.rs`, `src/icons.rs`: the side panel. `icon/pierre.py` writes `icons.rs`; run `cargo fmt` after it.
  `src/folder_icons.rs` has the icons of folders, `src/crumbs.rs` draws every path, and `src/checkouts.rs` lists the Git repositories.
- `src/folder.rs`: a folder as a grid. `src/folder/thumbs.rs` gets small pictures of files: from macOS, or from the cache that
  Linux desktops share, and `thumbs/ours.rs` makes those of pictures, fonts and models.
- `src/fileops.rs`, `src/fileops.m`: the menu of a file, the clipboard, copying, moving, the Trash and deleting.
- `src/picker.rs`: a window that chooses a file for a dialog of another app, its strip and its settings. `src/picker.m` finds the dialogs and
  puts paths in them, through macOS's Accessibility functions.
- `src/openin.rs`, `src/settings.rs`, `src/preferences.rs`: "Open in", settings and their screen.
- `src/theme.rs`: the themes as data, and all colours that follow from one. `src/theme/view.rs` is their choice in the settings.
- `src/system.rs`, `src/system/`: what differs between systems: `macos.rs`, `linux.rs`, `windows.rs`, and `unix.rs` for the first two.
- `src/system/freedesktop.rs`: the types of files, the apps and the default apps of a Linux desktop.
- `src/<area>/linux.rs`, `src/<area>/windows.rs`: the functions that `src/<area>.m` has on macOS, with the same names and arguments. See
  [Other systems](#other-systems).
- `macos/window.sh`: opens abp behind all windows, clicks and presses keys in it, and takes a picture. `window.m` goes into the app for that.
  What another app or the system has to do can't be tested with it, such as what another app does with a drag, or Cmd-C and Cmd-V, which need the app in front.
- `linux/`: the container for Linux, `package.sh` and in `share/` what it installs. `icon/other.py` draws the icons for Linux and Windows.
  `release/licences.py` lists the licences of everything in the program, for the packages. `windows/`: builds for Windows on a Mac, with libraries made from lists of names, not Microsoft's SDK.
- `src/update.rs`: updates. `src/update/`: `mac.rs` sets up Rune's updater for the app bundle, `view.rs` is the strip and the settings, and
  `trial.rs` is only for `release/try.py`.
- `release/`: `version.sh`, `notes.sh` and `manifest.sh` are what `release.yml` runs. `try.py` tries whole updates on this Mac.
- `quicklook/`: the Quick Look extension that `bundle.sh` puts in the app. `page.m` makes the page for a file, `colours.m` its
  colours, `check.sh` tests both without Finder.
- `finder/`: the extension for Finder's right-click menu, which hands files to the app. `src/menubar.rs`: the icon in the menu bar.
- `src/*.m`: Objective-C for what only macOS's own frameworks can do.
- `samples/`: a small file for each format. Tests read them, so don't reformat them.
- `src/demo.rs`: the demo mode (`ABP_DEMO`), which `demo/open.sh` sets. Whatever shows something of the computer or its account, such as
  installed apps, asks it first.
- `demo/`: makes the home folder of an invented person, for videos and tests by hand. `demo/README.md` has its story. `maker/world.py` holds the people and
  invoices, `maker/notes.py` the texts, `maker/repos.py` the repositories, and `maker/build.py` starts everything. Nothing in it may be about a
  real person, and nobody's pictures, fonts or music may go in. Dates are written `{{2026-11-12}}`, so that `--today` can move them. After a change run
  `demo/make.sh`, `demo/check.sh` and `shellcheck demo/*.sh`. For a new format add a file where Maya would have one.

## Architecture

A worker reads a file through the core and picks a viewer (`load.rs`). The result reaches the window's thread as a `Done`
message. Tables and lines stay in the core, and the window asks for the rows it shows.

- Blood is a static library behind a C ABI because its Rune bindings were Linux only.
- `src/media/`: `film.rs` lists the tracks, chapters and subtitles of a film, `subtitles.rs` reads subtitle files, and `more.rs` is the player's menu.
  Rune plays only the first sound of a file, so another one is played from a source that hides the rest: `OneSound` for MP4, and `Movie::read` with a
  track for the others.
- MKV, WebM and AVI are never converted to play: `core/movie.blood` writes an MP4 header for the frames where they are, and
  `Movie::copy` serves the two as one file to AVFoundation. What it accepts is not documented, so compare with ffmpeg after a change.
- Every file is untrusted. Damaged and huge files must end in a message, never a crash or a frozen window.
- A file opened from an archive is unpacked to `$TMPDIR/abplus-open-<pid>-<n>/<number>/`. Names in an archive never pick the place.
- `core/office*.blood`, `core/odp.blood` and `core/ppt.blood` write documents and slides as HTML for `src/web.m`. The page has no scripts; `src/office/page.js` runs
  in a world of its own beside it. Everything from a file has to go through `Out.text`, `dec`, `font_css` or a colour.
- A 3D model is read by `abp --read-model` in a sandbox (`model.rs`), because Apple's importers can crash. It hands back a
  SceneKit scene. glTF, 3MF and STL have readers of our own in `model.m`; `src/meshopt.h` unpacks glTF's packed shapes.
- A conversion reads files as the viewers do, and writes in a hidden folder beside the new file's place, from which only whole files
  move. `settle` never writes over a file. A new type goes in `FORMATS`, `Source::formats` and `make`.
- PDFs of pages are printed by `abp --print-page`, because WebKit prints only from a main thread. Tests can't start it, so
  `convert.sh` covers it. macOS's writer of USDZ needs scratch files outside its folder, which `run` in `model.rs` allows by name.
- The addresses `abplus:convert?file=…` and `abplus:compare?file=…&file=…`, which Finder's menu uses, can come from anywhere, so they
  only open a window.
- A comparison is a `Pane` with a second path in `with`. Both files are read by `convert::Source`, which already knows what a file is.
- An editor must save an untouched file byte for byte, which `samples_are_saved_as_they_were` checks. `Kept::save` is the only way to write
  a person's file: it finds changes by others, and swaps in a whole file.
- What replaces or closes a panel asks first with `ask_first` or `ask_for`, and gives a `Then` to go on with. Don't store an editor as
  the viewer of a type: files open for looking.
- A tab with `passing` is only for looking: `State::peek` puts the next file in it. `open_kept` and `keep_tab` make tabs that stay.
- `State::together` gives a file with all that are selected with it, for menus, keys and drags. What is done to files goes through `files::outermost`, so that
  nothing in a selected folder is copied or removed twice. In the tree, a press on an icon belongs to `side::handle`, which selects rows while it moves.
  Whatever else on a row takes a click asks `State::adds_row` first, and `drag::click_mods` for the keys, or a click with Cmd or Shift opens something.
- A drag to another program ends only when that program answers. One that hangs never does, macOS then refuses every other drag, and Rune panics on
  that. `begin_or_cancel` in `drag.m` turns the refusal into a cancelled drag, and `State::drag_refused` says why. `WINDOW_DRAG_HANGS=1 macos/window.sh` tries it. A panic ends AB+
  with the code 101 and no crash report; `log show` has what macOS said before it.
- `on_layout` tells nothing when another file takes the same place, so a viewer that measures itself needs a key of its own for each file.
- Reading the clipboard can make macOS ask the person. `ab_clipboard_files` reads it unasked only when macOS allows that, and otherwise the
  menu says how many files there are.
- Copies are made in a hidden folder beside their place and moved with `settle`, which never writes over a file.
- `checkouts.rs` goes through 180,000 folders in about 8 seconds, so it runs only when the list or the search page is opened, and never starts `git`.
- The viewers and editors of text and bytes must look the same. `hex.rs` is both, and `edit/text.rs` sets Rune's editor to the measures of
  `code.rs`. `Body::resume` also hands the folds over, and `Pane::scroll_to` the place, when one takes the other's place.
- Being refused a file doesn't put an app in the Full Disk Access list of macOS 27. Only the person can add it, with the + button there.
- `git::origin` and the groups of `checkouts.rs` read a repository's settings as text. Owners' pictures are the only thing that AB+ downloads by
  itself, and only for owners on github.com whose repositories are in the open list.
- `view::actions` has the buttons for the selected file. They are in the strip of tabs, and in the panel's toolbar when full screen hides the
  strip.
- The picture editor is a web view with scripts of our own, so nothing of a file may reach it but the picture itself. Its policy is in
  `edit/picture.m`. It talks to the app with requests to `abplus-edit://picture/app/…`, which `Inbox::hear` checks.
- The page never sends a finished picture. It sends each step and the pixels that were drawn, and `pixels.rs` does the same to the
  original file, so that depth, colours and pixels that nobody touched stay. A new step needs a place in `picture.ts` and in `Step`.
- Pictures and PDFs are to feel like one editor. A tool that both have goes in `TOOLS` of `tools.rs`, and one that only one of them has in
  `Marks::own` of its editor. The editor of PDFs follows what drawz does: a tool stays in use, a new shape is selected, a press beside
  text only ends it, sizes are thousandths of the width, and a run of changes to one mark is one step to undo.
- The page of the picture editor has no bar. It says what is in use with `bar/…` and `crop/…`, and the app calls `ab.tool`, `ab.color`,
  `ab.size` and `ab.act`. Its bar over a selection stays in the page, because on Linux nothing of Rune can be above a page.
- The steps and their undo history are those of `PictureEditor` of drawz.
- The page of the Markdown editor uses the web view of the picture editor, with the same policy: it loads nothing but its own parts, and its messages
  are checked in `Inbox::hear` of `rich.rs`. Rust reads and writes all Markdown. The page never sees it, only blocks, and sends a number for a block
  at the top that has not changed. A picture reaches the page only when `paper::beside` finds it in the folder of the file.
- A shortcut of that page has to be in `KEYS` of `rich.rs` too. On macOS and Windows all others go to the app before the page.
- `write.rs` keeps the source of every block that didn't change, and of a changed one what is around the edit. It reads its result again and compares it
  with the blocks. Until they agree it writes more anew, and if they never do, saving fails with a message and the file stays. What the editor can't show
  as formatted is a `Source` block. Don't add a kind of block without `same`, `close` and a line in `ALL` of `rich/tests.rs`.
- `ABP_TRY=list cargo test --release -- --ignored --nocapture edit::rich` saves each Markdown file of a list untouched, writes it all anew and makes random edits.
- "Edit text" and "Edit formatted" hand their edits to each other in `resume` (`edit::share`), so going from one to the other asks nothing.
- The PDF editor writes with Rust of our own, and a view of pages only shows the result. The editor asks the
  `View` of either system only for places of pages, lines of selected text, scrolling, zooming and pictures of pages. The mouse and the keys never reach it.
- A PDF is saved as an update after its old bytes. `Draft` is cheap to copy, so undo keeps whole ones. `Draft::verify` and `Read` read
  the new bytes before they replace the file. A file that `file.rs` can't read exactly is refused, never repaired.
- `Look` in `marks.rs` is all that a mark is made of. `look_of` gives none for a mark with something that `drawn` can't draw, and then it
  can only be moved, copied and removed. When `drawn` learns something, `look_of` has to let it through, and the tests list what it refuses.
- Every mark and field gets an appearance, or other programs show nothing. PDFKit draws notes at 24 points whatever their size, and draws
  fields in its own way, so check a change to `forms.rs` in Chrome too.
- A `PDFView` has no size when it is made, so `pdf_return` waits for one before it goes to a place.
- `drawn.rs` also runs in the tests on macOS, which compare it with PDFKit. `ABP_TRY=list cargo test --release -- --ignored --nocapture pdf::drawn::tests::try_files`
  does that for a list of PDFs: how far the pages are apart (above about 7 of 255 something is missing), and what part of the words is the same.
- Drawing a page can't be stopped from outside. `words::read` goes through it first, can be stopped, and refuses what is too much. `Shared::watch` leaves a
  thread behind that takes longer than 20 seconds, and gives up on the file after three.
- `hayro` takes every transparency group for an isolated one, so a blend inside it doesn't reach what is under it. `groups_of_marks` in `doc.rs` takes the
  groups off the looks of marks, or a highlight would hide its text. A page that needs this elsewhere gets a note.
- Everything that `View` in `drawn/view.rs` is asked is answered from what is known. Text that has not been read yet is asked for, and there later.
- `ABP_TRY=list cargo test --release -- --ignored edit::pdf::tests::try_files` moves a page in each PDF of a list and compares how the pages look.
- `facts` in `view.rs` fills the footer of a panel: `Body::summary` on the left, and the type, size and line endings on the right. While
  something is searched, `summary` starts with the count, because the find field shows that part.
- What scrolls uses `scrolls` or `scrolls_from` from `view.rs`, which fade its edges. The heading over a list is a `side::head`.
- Letters typed in the side panel go to its lists. `on_key` in `main.rs` keeps them from the shortcuts F and M and from the viewers.
- The search page has no `State`, so the repositories reach it through `KNOWN` in `checkouts.rs`.
- A new viewer needs an icon in `Viewer::like`. `is_for_any` says which ones are under the line in the menu.
- Rune glides an element from its old place to its new one when both have the same key. Name an element after what it shows, as `crumbs::key`
  does, not after its place.
- `grid.rs` refuses a table when `sheet.rs` and the core disagree about any cell.
- Rune sends Cmd-Z, Cmd-C and Cmd-V to a view only through the Edit menu, which needs the app in front.
- `files::list` says which folders are empty from their link count, and never opens them. Don't look into the folders of the home folder,
  `~/Library` or `/Volumes` before the person does, because macOS then asks for permission.
- Logs and Markdown are known by what is in them (`logs::suits`, `html::is_markdown`). Try a change on many real text files.
- Rune's diff keeps room for three digits, so `narrow_numbers` in `compare.rs` narrows each row. It relies on the keys of Rune's elements.
- Comparing folders opens only plain files, never follows links, and never reads a file that is only in iCloud, which would download it.
- A search in files has the same rules, and leaves out folders that macOS asks about unless it starts in them (`guarded` in `run.rs`). Text
  is read in blocks and never mapped. A format gets its `How` and its `Place` in `read.rs`, and its viewer goes there with `Body::go_to`.
- `matcher.rs` takes the end of a line out of every regular expression. Without that `[^a]*` would read the whole block again from each line.
- A viewer finds the match of a document by counting: `Hit::before` says how often the text comes before it in the page, slide or chapter.
- `ABP_TRY=list cargo test --release -- --ignored --nocapture try_files` reads models, books and notebooks from a list of paths.
- `core/ole.blood` reads the container that `.xls` and `.ppt` share. A stream's sectors can lead in circles and every count can be a
  lie, so loops end with the bytes, not with the count. `Placed` in `workbook.blood` holds cells by their place and limits the table.
- `samples/deck.ppt` was made from Microsoft's description of the format, not by PowerPoint.
- A repository is untrusted too, and its settings can name programs. Every `git` call goes through `command` in `git.rs`, which
  turns those off. A new kind of call needs a line in the test `a_repository_cannot_run_its_own_programs`.
- Changing a repository goes through `act` in `git/ops.rs`. It asks before hooks, filters and other programs of the repository run,
  and remembers the answer in `trusted.txt` beside the settings. A new `Op` that can run a hook names it in `Op::hooks`.
- An operation that depends on what the person saw, such as dropping `stash@{0}`, checks the hash first.
- A viewer with workers of its own waits for them in `poll` in headless runs. `Body::busy` is for viewers that wait for `State`.
- Workers wake the app through its `AppHandle`, not a window's waker, because the first window can close before the others.
- The tabs are in the titlebar, so every window needs `.titlebar(…)`. Without it macOS moves the window from a press on a tab.
- macOS reports where a dragged window is only about every 0.1 seconds. Rune takes that for a refusal and moves the window too, which
  flickers, so `ab_watch_mouse` holds the mouse events back. Injected events don't show this. It takes a real drag.
- Rune and WebKit don't repaint covered windows, so a blank web page in a background capture is not a bug.

- With the icon in the menu bar there can be no window at all. `State::win` then gives an empty one, and `some_window` opens one.
- Finder's extension is sandboxed, and macOS lets it hand over only types that `CFBundleDocumentTypes` in `bundle.sh` lists.
  Its menu can be tested without Finder by replacing `FIFinderSyncController.defaultController`.

Dialogs of other apps (`src/picker.m`):

- Only the app in front is watched, by a thread of its own, with an `AXObserver` that hears of new windows and sheets. Every question to an app can take
  a second, so none is asked on the main thread. While a picker is open, a timer also checks that its dialog is still there.
- A dialog is known by its `AXIdentifier`, `open-panel` or `save-panel`, which no language changes. The path goes through the sheet of
  Shift-Cmd-G. Its list first shows an old path, and Return would go there, so `go_to` waits until the list has the new one.
- Keys go to whatever is in front. `press_key` checks that this is the dialog's app right before each one. `keys_are_up` waits until the person has let
  go of Return and Escape, which would repeat in the dialog and could save a file.
- The button of a dialog that saves is never pressed. The button of one that opens can be on for what was selected before, so `give`
  looks for the new file or folder first.
- What can't be seen from outside: whether a dialog takes several files, and which types it accepts. Files that it shows in grey still go through
  the sheet of Shift-Cmd-G.

The Quick Look extension is sandboxed, may use about 100 MB and should answer within a second.

- It reads the start of a file or maps it, never the whole into memory. SQLite and ZIP files go through its own readers, because
  the core copies those.
- All text of a file goes through `ab_escape`, and the page's policy blocks scripts and loading.
- macOS asks it only for the exact types in `quicklook/Info.plist`, not for types that conform to them. An ending that macOS has no
  type for needs one in `bundle.sh` too.
- `.github/workflows/build.yml` signs with the secrets `SIGNING_CERTIFICATE` (a PKCS#12 file in base64) and
  `SIGNING_CERTIFICATE_PASSWORD`. Keep signing in a job of its own, so that no dependency or downloaded tool runs beside the key.
- That certificate is a "Developer ID Application". `notarize.sh` has Apple check the app, with a key of App Store Connect in `NOTARY_KEY`,
  `NOTARY_KEY_ID` and `NOTARY_ISSUER_ID`. Apple wants the hardened runtime, which `sign.sh` turns on for every certificate. It forbids an app
  to load libraries of others or to make code while it runs, and to send Apple events without an entitlement.
- An ad hoc signature is enough on the Mac that built it.

## Other systems

Linux is tested. Windows is only compiled and nobody has run it, so say so wherever it is mentioned.

- Callers don't ask which system they are on. An area declares its functions as `extern "C"` for macOS, and elsewhere takes the ones of the
  same names from `linux.rs` or `windows.rs` in its folder. Its `WORKS` is false until they do something. `viewer::missing` then takes the
  viewer out of the list with a note, and `Source::can_become` the conversions. Set it to true when the area is done.
- `fileops`, `openin` and `settings` have a file for macOS too, with the same functions in Rust. `fileops/other.rs` and
  `drag/other.rs` are for both others.
  Reading the clipboard takes a moment there, so `with_clip` hands over what is on it when it has arrived.
- A test that needs such an area has `ignore = "later: …"` outside macOS. Remove that with the stubs.
- Shortcuts are written with `mod`, which is Cmd on macOS and Ctrl elsewhere. `cmd` is the key with the logo. Outside macOS there is no menu
  bar to run them, so `commands::on_key` does. Two shortcuts that differ only in Ctrl collide there.
- `system::move_new` never writes over anything, and is what `settle` uses. Linux renames with `RENAME_NOREPLACE`, or gives a file a second
  name first, and Windows uses `MoveFileExW` without its flag for replacing. A disk that can do none of these gets a check and then a rename, and what
  another program puts there between the two is lost. For folders on Linux the second name is no way out.
- One file does for Linux and Windows where the code is portable: `picture/plain.rs` and `office/plain.rs`.
- On Linux a film always plays from a `ByteStream` of ours, never from a path. For a path GStreamer picks parts that can go to the network or to other
  files. `allowed` in `media/gst.rs` keeps those out where we build the pipeline. Everything there has a time limit, because plugins can hang.
- `media/gst.rs` has a table of codecs with their Debian packages, for the message about a missing one.
- The picture of a paused film on Linux arrives only while the window draws, so whatever seeks calls `go` or `await_picture`.
- Pictures outside macOS: `decode.rs` reads, `encode.rs` writes, `colours.rs` changes profiles (moxcms) and `facts.rs` holds EXIF, XMP, IPTC and the
  resolution. A type that would lose a profile or depth isn't offered: `writes` says which. `heif.rs` is libheif, loaded when it is needed.
- Libraries of a Linux system are loaded with `library!` from `system/library.rs`, so that AB+ starts without them. Never link one.
- `office/plain.rs` reads RTF, DOC and ODT to a `Paper`, and `write.rs` writes that. `samples/old.doc` and `old.odt` were made by LibreOffice.
  To check what is written, open it in LibreOffice and compare the text with `textutil -convert txt`.
- After a file is changed on the Mac, the container can see it cut short or not at all for a while. `docker restart` helps.
- `model/linux.rs` shuts in the process that reads a model. Landlock keeps it from files, except those beside a glTF or OBJ file for reading, and seccomp
  has a list of the few calls that it may make. Both must hold, or nothing is read. What the process does before `shut_in` must not depend on what is in the
  model, and a new call that reading needs goes in the list. `a_reader_reaches_nothing_else` tries what must fail. Windows has no such thing yet, so
  `WORKS` is false there.
- What the process hands back is untrusted too. `Scene::read` checks every number and place in it before anything is drawn.
- A model is drawn on a thread with a device of the graphics card of its own, and read back as pixels, so a large one never holds up the window. While it
  turns, a large shape has fewer triangles and the picture is made smaller until it is quick enough, and a full one follows. This works without a window, so small pictures and tests use it too.
- The drawn models and fonts also run in the tests on macOS. `ABP_TRY=list ABP_OUT=folder cargo test --release -- --ignored --nocapture model::drawn::tests::try_files`
  draws a list of models into a folder and says how long that takes.
- The letters in the font viewer are drawn by Rune from the file itself (`El::glyph_run`), after `layout.rs` has placed them.
- `build.rs` makes the core with Blood, or takes the one that `ABP_CORE` names. On Windows it is a DLL, because Blood makes no static library there.
  Without `LIB`, a check for Windows leaves the core out with a warning.
- SQLite files are written by the system's library on macOS, by one that Cargo compiles on Linux, and by `winsqlite3.dll` on Windows.
- The tabs are in the titlebar everywhere. On X11 Rune draws the frame only with `own_frame`, which `tabs::titlebar` sets. The window's
  buttons can be at both ends: `Cx::chrome_insets` says how much room they take.
- `launch::is_first` keeps one AB+ running, except with `ABP_SETTINGS` and in builds with `tooling`. Commands that need no window are run before it.
- Linux opens files by their type, not by their ending. `linux/share/mime.xml` has the types that shared-mime-info lacks, and
  `local.lab.abplus.desktop` lists what AB+ opens. Folders are left out, or AB+ could become the file manager of a small desktop.
- Rune opens most libraries by name when it starts, so `dpkg-shlibdeps` misses them. `linux/package.sh` lists them.
- Rune has no `native_view_under` on X11, and its `NativeView` has no handle there until its place is in a window. A page is above everything
  that Rune draws, so Rune hides it behind menus and dialogs, and `src/web/still.rs` puts a picture of it there. A new layer over the
  panels has to count in `window` in `view.rs`.
- Web pages on Linux are WebKitGTK, in `src/web/linux.c`. `build.rs` makes a library of it that is inside `abp` and is loaded with the first page, so that
  AB+ starts without WebKitGTK. The page is a GTK window inside Rune's X11 window, which is why `prepare` asks winit for X11.
- X11 gives keys to the window under the pointer when one around it has the keyboard, so a page hears keys only while it has it itself
  (`hear_keys`). Keys that it has no use for come out of `keys`, and `on_key` in `main.rs` runs them.
- GTK runs only in `pump`, which a thread asks for when something is due. What it changes shows only when `absorb` says so.
- No page is loaded from `file:` outside macOS. `src/web/serve.rs` answers for the files beside a page, follows links and refuses what is
  outside its folder. Scripts, other sites and other files are each stopped in more than one place. If one can't be set up, no page shows.
- After a change to web pages run `linux/web-check.sh`. The container needs `linux/seccomp.json`, Docker's own rules plus the calls that bubblewrap makes.
- `src/web/windows.rs` is WebView2 through the crate `webview2-com`, which brings Microsoft's loader. `windows/shim/` has what that loader
  takes from Microsoft's C library.

Updates use `rune-update`, but not its `UpdaterService`, which downloads before the person agrees and hands over no notes.

- `Cargo.toml` has the only version. `bundle.sh` puts it in every `Info.plist`, with `version.sh number` as `CFBundleVersion`, because
  macOS takes the extension with the highest one.
- `release.yml` makes a draft. The key `UPDATE_SIGNING_KEY` is only in its step "Sign", where `manifest.sh` runs with `jq` and OpenSSL. Never
  give a secret to a job that builds something or runs code from a pull request.
- The signature covers the name of the artifact but not the notes, so that name has the checksum of the notes, which `Releases::check` compares.
- Only builds with `ABP_RELEASE` set update themselves, and `ABP_SETTINGS` turns that off too.
- The new version runs with `--stage-warm` before it is installed and with `--apply-update` to take the old one's place. `help_if_asked`
  handles both and has to stay before anything else that starts the app.
- After a change here or in how AB+ starts and quits, run `release/try.py`, whose first lines say how.

## Colours

Nothing outside `src/theme.rs` names a colour for one theme, or asks which theme it is.

- Take surfaces, text, lines and buttons from the kit (`k.c.text_muted`). Take what has a meaning from `theme::hues(k)`: `red` for deleted and
  failed, `green` for added, `amber` for changed, `mark` behind what was found. `k.dark` is only for strengths, such as an `alpha`.
- Rune's views of code don't know our colours: give `CodeEditor` and `DiffView` `.syntax_theme(theme::syntax(k))`, and `Markdown`
  `.style(theme::markdown(k))`. Selectable text needs `.selection_color(view::selection())`.
- A page that we write uses CSS variables, and gets them with the script `theme::dress_page(k)`. Views that macOS draws get
  `theme::paint(k)`. Both are told again when `hues(k).theme` or the `Paint` is another one, not when `k.dark` is.
- White is for what is a sheet of paper: PDFs, slides, documents, a signature. What belongs to a file keeps its colours.
- A colour with a new meaning is a field of `Hues`, with its values for the light and the dark theme in `derive`. The tests hold every theme to
  the contrast of its text, and added and deleted apart for people who don't see red and green.
- Don't show a meaning by colour alone: a sign, a letter or a word goes with it.

## Testing on someone's Mac

- `ABP_SETTINGS=file` keeps a test run away from the real settings.
- To try the extension, change the bundle IDs of a copy, register it with `lsregister -f` and `pluginkit -a`, and undo both after
  (`pluginkit -r`, `lsregister -u`). `qlmanage -p -o` crashes on extensions; a `QLPreviewView` in a window off screen works.
- Never press the default-app buttons in a test: they change the Mac's real defaults.
- `ABP_DIALOGS_OF=name` lets AB+ watch only the program with that name for dialogs. Always set it in a test, or the test takes over the dialogs of
  the person. An `abp` that a terminal starts has the terminal's Accessibility permission.

## Coding Conventions

- Prefer colocation.
- Avoid verbose code comments; write self-explanatory code. Comments are acceptable for:
  - Explaining complex logic, workarounds, or decisions
  - Documenting public APIs (functions, classes, modules)
  - TODO/FIXME notes
  - When the user specifically asks for comments
- Prefer early returns and guard clauses over nested conditionals.
- Check for existing utilities before creating new ones. Avoid duplication.
- Remove dead and commented-out code; don't preserve old APIs unless asked.
- Line endings are LF, on every OS.
- When moving or relocating code, don't leave a re-export behind for backwards compatibility. Update every importer to point at the new location and delete the old definition, so there is a single source of truth.
- UI text is in simple English and says what happened. It describes a program: AB+ doesn't look, know, want or remember, and nothing is
  advertised.
- Tips about modifier keys go only in the list of tips in `preferences.rs`, not in menus or tooltips.

## Commits

Commit after each milestone: once a coherent step works and `./checks.sh` passes, commit it before starting the next one.
Don't save everything for a single commit at the end.

Prefer committing on the currently checked out branch, unless specified otherwise.

## Documentation

When changing what users see, update README.md and AGENTS.md in the same change. Documentation must not go stale.
