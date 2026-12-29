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
| Table | CSV, TSV and other delimited text, Excel (`.xlsx`), SQLite, Parquet, lists of JSON objects, JSON lines |
| Tree of keys and values | JSON (also with comments, JSON5, JSON lines, notebooks), YAML, TOML, INI, `.env`, `.properties`, XML, property lists (text and binary) |
| Files in folders | ZIP and everything built on it that isn't shown as something else (JAR, APK, IPA, EPUB, Python wheels), TAR (also in gzip, zstd or xz), and through macOS 7-Zip and RAR |
| Pages | PDF (up to 64 MB) |
| Picture | PNG, JPEG, GIF, WebP, SVG, BMP, ICO, and through macOS HEIC, AVIF, TIFF, Photoshop, ICNS |
| Slides | PowerPoint (`.pptx`, `.ppsx`, `.potx`). Not `.ppt` |
| Document | Word (`.docx`, `.dotx`), and more simply `.doc`, RTF and OpenDocument text (`.odt`) |
| Text | Markdown (formatted), any text file, and the text of Word, RTF and OpenDocument files |
| Player | MP4, MOV, MKV, WebM, AVI, MP3, M4A, WAV, AIFF, FLAC, Ogg and others that macOS plays. See [below](#video-and-sound) for the codecs |
| Web page | HTML, saved pages (`.mhtml`, `.webarchive`) and mail (`.eml`) |
| Hex | Everything else |

A file compressed with gzip, zstd or xz opens as what is inside it.

In a table, click a header to sort: up, down, then back to the file's order. Click a row to read all of its
fields. Cmd-F filters, Cmd-] and Cmd-[ go to the next and previous file in the folder.

A Parquet file opens at once however large it is, because only the rows on screen are unpacked. Lists, maps and structs show
as JSON, and times that are in UTC say so. Filtering and sorting go through as many of its first rows as fit in about 1 GB of
memory, up to 20 million, and a note above the table says when that isn't all of them. Encrypted columns and LZO
compression can't be read.

## Viewers

Each panel has a picker with the viewers that suit its file. The one picked last becomes the one for that type.

- **Table** for CSV, spreadsheets, databases and lists of JSON objects
- **Files** for archives, with **Table** as a plain list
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

## Archives

Click a file in an archive to open it in a new tab, in the viewer for its type. An archive in an archive opens the same way.
The line under the name says which archive a file is from. Folders fold, and Cmd-F finds files by name.

Only the file that you open is unpacked, read-only, into a private folder that goes when AB+ quits. A name in an archive can't
make it go anywhere else, and links are not followed. AB+ doesn't unpack files over 1 GB, files over 17 MB that grow more
than 200 times, or files with a password. macOS has to unpack all of a 7-Zip or RAR archive to list it, and only what is in its first 1 GB is
listed.

## Quick Look

Press Space on a file in Finder to see it as AB+ shows it, in light or dark. The preview comes with the app: open AB+ once
after installing it. System Settings > General > Login Items & Extensions > Quick Look turns it on and off.

- **Tables**: TSV, JSON lines, Parquet and every table of an SQLite database
- **Trees**: JSON and property lists
- **Text with colours**: source code, YAML, TOML, INI, XML and other config files
- **Lists of files**: ZIP, TAR and compressed TAR. Other files compressed with gzip, zstd or xz show what is inside
- **Hex**: files without an ending that aren't text, and `.bin`

A preview shows the start of a large file, such as 500 rows or 3,000 lines, and says so. Pictures, PDF, video, web pages,
Markdown and Office documents keep macOS's own previews. So do CSV files, which macOS gives to no other app, and `.ts`, which
it takes for video.

## Video and sound

macOS decodes everything, and AB+ reads the containers that it can't. For MKV, WebM and AVI these codecs play:

- Video: H.264, HEVC, VP9, AV1 (on Macs that have a decoder for it), MPEG-4 without B-frames, MPEG-1, MPEG-2, ProRes, Motion JPEG and DV
- Sound: AAC, MP3, MP2, Opus, Vorbis (on newer versions of macOS), FLAC, Apple Lossless, Dolby Digital, Dolby Digital Plus, PCM, A-law and µ-law

WebM files with VP8 open in WebKit's player, with its own buttons. Other codecs, such as DivX 3, Windows Media, Theora and
most Xvid files (they have B-frames), get a message with the codec's name. If only the sound can't play, the picture does
and the toolbar says so. Of several tracks, the file's default one plays. There are no subtitles.

A large MKV takes a few seconds to open, as every frame is looked up first.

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

Tabs, splits and windows come back at the next start, unless Settings says otherwise. Cmd-P finds a file in the side panel's
folder by a few letters of its name or path, and shows the last files opened first. It leaves out what builds make, such as
`node_modules`.

When a file changes on disk, AB+ reads it again and keeps the search, order, folds and place. At the end of a log it stays at
the end. Playing media are left alone.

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
  `archive.blood` lists and unpacks archives,
  `formats.blood` and `workbook.blood` are the other readers, `tree*.blood` read data and config files
  as a flat list of keys and values (`src/data.rs` draws it), `parquet*.blood` read Parquet files page by page,
  `office*.blood` turn Word and PowerPoint files into HTML (`src/office.rs` shows it),
  `matroska.blood` and `avi.blood` find the frames of a film, `movie.blood` lists them as an MP4 for macOS,
  `query.blood` filters and sorts, and `abi.blood` holds the C functions the window calls.
- `src/` is the Rune window. `core.rs` binds the library, which `build.rs` compiles.
  `window.rs` and `tabs.rs` are windows and tabs, `pane.rs` is one open file, and `viewer.rs` says which viewers suit it.
  `archive.rs`, `code.rs`, `data.rs`, `web.rs`, `office.rs` and `media.rs` are the viewers that draw themselves. `side.rs` and `files.rs` are the side
  panel, `openin.rs` is "Open in", and `settings.rs` holds the settings and default apps. The `.m` files talk to macOS.
- `quicklook/` is the Quick Look extension, in Objective-C on the same Blood library.
- `icon/AppIcon.icon` is the icon, which Icon Composer can edit. `icon/build.sh` compiles it (this needs the full Xcode).
- `samples/` has one small file for each format. The tests read them.

To add a format, recognise it in `open.blood`, return a `Doc` from a reader (`Grid` builds a table), and add a sample.
For a preview in Finder, add its type to `quicklook/Info.plist`.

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
