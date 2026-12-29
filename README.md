# AB+

The universal recipient: opens any file and shows what is in it. A [Blood](https://blood-lang.org) core reads the file, and
[Rune](https://github.com/anomalyco/rune) draws the window.

```sh
./bundle.sh                       # builds dist/AB+.app
rm -rf /Applications/AB+.app && mv dist/AB+.app /Applications/   # installs or updates it
ln -s "$PWD/abp" ~/.local/bin/abp   # once, for the command
abp data.csv
```

You need Blood 0.0.26 in `~/.blood`, Rust 1.99 or newer and the Xcode command line tools. macOS only for now.

## Formats

| Shown as | Formats |
|---|---|
| Table | CSV, TSV and other delimited text, Excel (`.xlsx`), SQLite, lists of JSON objects, JSON lines |
| Tree of keys and values | JSON (also with comments, JSON5, JSON lines, notebooks), YAML, TOML, INI, `.env`, `.properties`, XML, property lists (text and binary) |
| List of files | ZIP and everything built on it, TAR |
| Pages | PDF (up to 64 MB) |
| Picture | PNG, JPEG, GIF, WebP, SVG, BMP, ICO, and through macOS HEIC, AVIF, TIFF, Photoshop, ICNS |
| Slides | PowerPoint (`.pptx`, `.ppsx`, `.potx`). Not `.ppt` |
| Document | Word (`.docx`, `.dotx`), and more simply `.doc`, RTF and OpenDocument text (`.odt`) |
| Text | Markdown (formatted), any text file, and the text of Word, RTF and OpenDocument files |
| Columns only | Parquet. The `parquet` package can't hand out values yet |
| Player | MP4, MOV, MP3, M4A, WAV, AIFF, FLAC, Ogg and others that macOS plays. Not WebM video, MKV or AVI |
| Web page | HTML, saved pages (`.mhtml`, `.webarchive`) and mail (`.eml`) |
| Hex | Everything else |

A file compressed with gzip, zstd or xz opens as what is inside it.

In a table, click a header to sort: up, down, then back to the file's order. Click a row to read all of its
fields. Cmd-F filters, Cmd-] and Cmd-[ go to the next and previous file in the folder.

## Viewers

Each panel has a picker with the viewers that suit its file. The one picked last becomes the one for that type.

- **Table** for CSV, spreadsheets, databases and lists of JSON objects
- **Tree** for JSON, YAML, TOML and other data and config files
- **Code** with colours, folding (from brackets, indentation or tags), search and line wrap
- **Formatted** for Markdown, **Web page** for HTML and saved pages, **Player** for video and sound
- **Slides** for PowerPoint, **Document** for Word, RTF and OpenDocument text
- **Picture**, **Pages** (PDF), **Plain text** and **Hex**, which takes any file

In a tree, click a row to fold it and to see its value and path in full. Alt-click folds all it holds. The arrow keys move
and fold, Cmd-G goes to the next match of a search. A tree holds up to 20 million values of a file of up to 1 GB, and lists
up to a million rows at once.

Slides are scaled to the panel, one after another, with a strip of small ones to jump. The arrow keys go from slide to
slide, and a button shows the speaker notes. Common charts are drawn from the values in the file; other charts are a box
with their title. Animations are left out.

A Word document is one long sheet for each section, with a dashed line at a page break. Its header comes once at the top,
and notes and footer at the end. `.doc`, RTF and `.odt` files are read by macOS, which leaves out pictures and page headers.
Cmd-F marks all matches, and Cmd-G goes to the next. Documents and slides never run code or load anything from outside the
file, and their links open in the browser.

Web pages open with scripts and content from other sites off. The strip above a page turns them on.

## Tabs, windows and panels

| Do this | To get this |
|---|---|
| Click a file in the side panel | It opens in the panel in use |
| Cmd-click it, or drop it on the strip of tabs | A new tab |
| Drag it, or a tab, to the edge of a panel | A split |
| Drag a tab out of the window | A window of its own |
| Drag a tab to another window's strip | It moves there |

Cmd-T and Cmd-W open and close tabs, Cmd-N opens a window, Cmd-Shift-[ and Cmd-Shift-] go through the tabs, and Cmd-Shift-W
closes a panel. The View menu can merge all windows.

A tab is also its file. Drop it on Finder or another app to copy or open the file there; rows of the file tree work the
same way. Dropped on the desktop, or where nothing takes files, a tab gets a window of its own.

The buttons at the right of a file let it fill the window (Shift-Cmd-M) or the whole screen (Shift-Cmd-F). Escape goes
back.

## Side panel

Favorites sit above the folder tree. Add one with the star on a row, from its menu, or by dragging it there.
Click the folder's name for the folders around it. Cmd-B hides the panel and Cmd-Shift-O picks a folder.

## Open in

The button at the end of the toolbar opens the file in the app used last for its type. Its arrow lists more apps, the installed
terminals (which open in the file's folder) and Finder. Cmd-Shift-E uses the last app, Cmd-Ctrl-T the last terminal.

## Settings

Settings (Cmd-,) can make AB+ the default app for all the types it lists, or for one group of them. It notes the app that
each type had, so "Restore previous apps" can undo it. HTML is left out, because on macOS its default app is tied to the
default browser. Settings are kept in `~/Library/Application Support/AB+/settings.txt`.

## Layout

- `core/` is the Blood library. `open.blood` recognises formats, `delimited.blood` is CSV,
  `formats.blood` and `workbook.blood` are the other readers, `tree*.blood` read data and config files
  as a flat list of keys and values (`src/data.rs` draws it), `office*.blood` turn Word and PowerPoint files into HTML
  (`src/office.rs` shows it), `query.blood` filters and sorts, and
  `abi.blood` holds the C functions the window calls.
- `src/` is the Rune window. `core.rs` binds the library, which `build.rs` compiles.
  `window.rs` and `tabs.rs` are windows and tabs, `pane.rs` is one open file, and `viewer.rs` says which viewers suit it.
  `code.rs`, `data.rs`, `web.rs`, `office.rs` and `media.rs` are the viewers that draw themselves. `side.rs` and `files.rs` are the side
  panel, `openin.rs` is "Open in", and `settings.rs` holds the settings and default apps. The `.m` files talk to macOS.
- `icon/AppIcon.icon` is the icon, which Icon Composer can edit. `icon/build.sh` compiles it (this needs the full Xcode).
- `samples/` has one small file for each format. The tests read them.

To add a format, recognise it in `open.blood`, return a `Doc` from a reader (`Grid` builds a table), and add a sample.

## Tests

```sh
(cd core && blood test)
cargo test --release
```

The `tooling` feature turns on Rune's headless flags:

```sh
cargo run --release --features tooling -- --snap out.png --settle -- samples/people.csv
```

## Credits

The file icons and the look of the file tree come from [Pierre's trees](https://trees.software), under the Apache License 2.0. See
`icon/PIERRE-LICENSE.md` for the licence and what was changed.
