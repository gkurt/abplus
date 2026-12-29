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
| Text | Markdown (formatted), any text file, and the text of Word, RTF and OpenDocument files |
| Columns only | Parquet. The `parquet` package can't hand out values yet |
| Hex | Everything else, audio and video included |

A file compressed with gzip, zstd or xz opens as what is inside it.

In a table, click a header to sort: up, down, then back to the file's order. Click a row to read all of its
fields. Cmd-F filters, Cmd-] and Cmd-[ go to the next and previous file in the folder.

In a tree, click a row to fold it and to see its value and path in full. Alt-click folds all it holds. The arrow keys move
and fold, Cmd-G goes to the next match of a search. A tree holds up to 20 million values of a file of up to 1 GB, and lists
up to a million rows at once.

## Side panel, split view and settings

The side panel shows a folder. Click a file to open it in the panel in use, or drag it onto the edge of a panel to
split it (the middle replaces what is there). Files dragged in from Finder work the same way. Cmd-B hides the side panel,
Cmd-Shift-O picks its folder and Cmd-Shift-W closes a panel.

Settings (Cmd-,) can make AB+ the default app for all the types it lists, or for one group of them. It notes the app that
each type had, so "Restore previous apps" can undo it. Settings are kept in `~/Library/Application Support/AB+/settings.txt`.

## Layout

- `core/` is the Blood library. `open.blood` recognises formats, `delimited.blood` is CSV,
  `formats.blood` and `workbook.blood` are the other readers, `tree*.blood` read data and config files
  as a flat list of keys and values (`src/data.rs` draws it), `query.blood` filters and sorts, and
  `abi.blood` holds the C functions the window calls.
- `src/` is the Rune window. `core.rs` binds the library, which `build.rs` compiles.
  `pane.rs` is one open file, `files.rs` the folder tree, `settings.rs` the settings and default apps
  (through `defaults.m`), and `view.rs` and `preferences.rs` draw it all.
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
