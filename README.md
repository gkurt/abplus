# AB+

The universal recipient: opens any file and shows what is in it. A [Blood](https://blood-lang.org) core reads the file, and
[Rune](https://github.com/anomalyco/rune) draws the window.

Get `ABplus-…-mac-arm64.zip` from [the newest release](https://github.com/gkurt/abplus/releases/latest), unpack it and move AB+ to the
Applications folder. It needs macOS 15 or newer and a Mac with Apple silicon.

Apple has not checked the app, so macOS refuses to open it the first time. Open it once, close the message, and press "Open Anyway" under
System Settings > Privacy & Security. This is needed once, and not after updates.

To build it instead:

```sh
./bundle.sh                       # builds dist/AB+.app
rm -rf /Applications/AB+.app && mv dist/AB+.app /Applications/   # installs or updates it
ln -s "$PWD/abp" ~/.local/bin/abp   # once, for the command
abp data.csv
```

You need Blood 0.0.26 in `~/.blood`, Rust 1.99 or newer, CMake, pkg-config and the Xcode command line tools. The first bundle build downloads
and checks the sources of the subtitle libraries. For a plain Cargo build, install `libass` and `ffmpeg` with Homebrew to enable
styled and bitmap subtitles. This is for macOS. For the others see [Linux and Windows](#linux-and-windows).

## Linux and Windows

AB+ runs on Linux. The Windows version compiles, but nobody has run it.

```sh
sudo apt install ./abplus_0.1.0_amd64.deb    # Debian, Ubuntu and what is built on them
tar xf abplus-0.1.0-linux-x86_64.tar.gz && abplus-0.1.0-linux-x86_64/install.sh   # others: installs in ~/.local
```

On other distributions AB+ needs Vulkan with a driver (Mesa has one that works without a graphics card), `libxkbcommon`, for X11 also
`libxkbcommon-x11`, and `xdg-utils` and `shared-mime-info`. The window for picking files comes from `xdg-desktop-portal`, which desktops have.

Nearly everything is there on Linux and Windows too, with these differences:

- **3D models** open on Linux as glTF, STL, OBJ, PLY and 3MF, drawn by AB+ itself. USD, Collada, Alembic and SceneKit files need macOS, and
  open as text, as the files in them or as bytes, with a note that says so. A model is read only where the process that reads it can be shut in,
  which takes Linux 5.13 or newer with Landlock turned on. Elsewhere a message says that. They don't open on Windows.
- **Fonts** are read and drawn by AB+ itself.
- **PDFs** are drawn by [hayro](https://github.com/LaurenzV/hayro), which is Rust alone, and not by the system. The footer says so when some
  of a page can't be drawn, such as text whose font is not in the file. A page that takes longer than 20 seconds, or that would need too much
  memory, has a message in its place. PDFs with a password don't open, and the text in scanned pages can't be recognized.
- **Styled and bitmap subtitles** use a separate helper on Linux. To build it, install `libass-dev`, `libavcodec-dev` and
  `libavutil-dev`. The Debian package pulls in their runtime libraries. Without the helper, ASS and SSA use basic text.
- **Video and sound** play on Linux through GStreamer, in the packages `gstreamer1.0-plugins-base`, `gstreamer1.0-plugins-good` and
  `gstreamer1.0-libav` on Debian and Ubuntu. When a codec needs another package, a message names both. On Windows Media Foundation plays
  them, and sound shows without its waveform. Converting them needs `ffmpeg`, and only types that it has an encoder for are offered.
- **Pictures** are read and written by AB+ itself. HEIC and AVIF need `libheif` on Linux, in the packages `libheif1`, `libheif-plugin-libde265`
  and `libheif-plugin-dav1d`, and `libheif-plugin-x265` and `libheif-plugin-aomenc` to write them. They don't open on Windows. JPEG 2000
  is read but not written.
- **`.doc`, RTF and `.odt`** files are read by AB+ itself, so they convert to each other, to Word and to text without another program.

Pages, mail, books, notebooks and documents are shown by a part of the system. On Linux that is WebKitGTK, with bubblewrap and
xdg-dbus-proxy to shut the pages in. AB+ starts without them, and a page then says what is missing:

| System | Packages |
|---|---|
| Debian, Ubuntu | `libwebkit2gtk-4.1-0 bubblewrap xdg-dbus-proxy`, and `libwebkit2gtk-4.1-dev` to build AB+ |
| Fedora | `webkit2gtk4.1 bubblewrap xdg-dbus-proxy`, and `webkit2gtk4.1-devel` |
| Arch | `webkit2gtk-4.1 bubblewrap xdg-dbus-proxy` |

They need X11, or XWayland on a Wayland desktop, also to make PDFs. Where the system forbids user namespaces, no page is shown, because
WebKit can't shut it in. On Windows it is WebView2, which comes with Windows 11. That part has never run.

Shortcuts have Ctrl in place of Cmd. Three differ, because Cmd and Ctrl are one key there: Ctrl-Shift-C opens the folder in a terminal,
Ctrl-Alt-N moves a tab to a new window, and Ctrl-Alt-M merges all windows. There is no menu bar. The button with three lines, or
F10, opens a menu with every command, and so does the command menu (F1). Ctrl-Q quits.

On Linux:

- A second `abp file`, or a double click on a file, opens a tab in the window that is there. `abp --new-window` opens another window.
- Files are copied, cut and pasted between AB+ and the file managers of GNOME, KDE, Xfce and others. Cut files are moved when they are
  pasted. Delete moves a file to the Trash, and Shift-Delete deletes it after a question.
- "Open in" lists the installed apps for a file, terminals, and Claude Code if it is installed.
- The settings can make AB+ the default app once it is installed. Its package adds types that Linux doesn't know, such as Parquet and JSON lines.
- The settings have an icon for the tray. KDE and most bars show it, and GNOME does with an extension.
- A tab that is dragged out of the window gets a window of its own. Only on macOS do other apps get its files; rows of the file tree can be
  dragged to them everywhere.
- Updates come with the packages.

On Windows, `register.ps1` in the ZIP file adds AB+ to "Open with" and `abp` to the PATH, for the current user.

7-Zip and RAR files need `bsdtar`, which is in the package `libarchive-tools` on Debian and Ubuntu, and on Windows as `tar`. Settings are in
`~/.config/abplus` on Linux and in `%APPDATA%\abplus` on Windows.

```sh
cargo build --release     # on Linux, with Blood installed or a ready core in ABP_CORE
linux/run.sh cargo test --release -j 6   # on a Mac, in a container
linux/run.sh linux/package.sh            # the .deb and .tar.gz, in dist/
windows/build.sh          # on a Mac: abp.exe and viewcore.dll, which stay together
windows/package.sh        # the same as a ZIP file, in dist/
```

## Formats

| Shown as | Formats |
|---|---|
| Table | CSV, TSV, PSV and other delimited text, Excel (`.xlsx`, and `.xls` from Excel 97 on), OpenDocument spreadsheets (`.ods`), SQLite, Parquet, lists of JSON objects, JSON lines |
| Tree of keys and values | JSON (also with comments, JSON5, JSON lines), YAML, TOML, INI, `.env`, `.properties`, XML, property lists (text and binary) |
| Files in folders | ZIP and everything built on it that isn't shown as something else (JAR, APK, IPA, Python wheels), TAR (also in gzip, zstd or xz), and through macOS 7-Zip and RAR |
| Log | Logs with times or levels, also with terminal colours, JSON lines and web server logs. What is in a file counts, so `.txt`, `.out`, `app.log.2026-12-29` and names with no ending work too |
| Pages | PDF |
| Picture | PNG, JPEG, GIF, WebP, SVG, BMP, ICO, HEIC, AVIF, TIFF, Photoshop, JPEG 2000, JPEG XL, ICNS, binary PGM and PPM |
| Notebook | Jupyter (`.ipynb`) |
| Book | EPUB, unless it is protected |
| 3D | glTF (`.glb`, `.gltf`), STL, OBJ, PLY, 3MF, USD (`.usdz`, `.usdc`, `.usda`), Collada, Alembic and SceneKit |
| Font | TrueType, OpenType, collections of them, WOFF and WOFF2 |
| Slides | PowerPoint (`.pptx`, `.ppsx`, `.potx`, and `.ppt` from PowerPoint 97 on) and OpenDocument presentations (`.odp`) |
| The preview in the file | Pages, Numbers and Keynote (`.pages`, `.numbers`, `.key`) |
| Document | Word (`.docx`, `.dotx`), and more simply `.doc`, RTF and OpenDocument text (`.odt`) |
| Text | Markdown (formatted, also in a `.txt` file or a `README`), any text file, and the text of Word, RTF and OpenDocument files |
| Player | MP4, MOV, MKV, WebM, AVI, MP3, M4A, WAV, AIFF, FLAC, Ogg and others that the system plays. See [below](#video-and-sound) for the codecs |
| Web page | HTML, saved pages (`.mhtml`, `.webarchive`) and mail (`.eml`) |
| Hex | Everything else |

A folder opens as a grid of what is in it, and one with a Git repository also as a [repository](#git-repositories).

A file compressed with gzip, zstd or xz opens as what is inside it.

In a table, click a header to sort: up, down, then back to the file's order. Click a row to read all of its
fields. Cmd-F opens a field that filters, and Escape closes it. Cmd-] and Cmd-[ go to the next and previous file in the folder. Documents, pictures, videos and sound also have buttons for
the next and previous file of the same kind.

A Parquet file opens at once however large it is, because only the rows on screen are unpacked. Lists, maps and structs show
as JSON, and times that are in UTC say so. Filtering and sorting go through as many of its first rows as fit in about 1 GB of
memory, up to 20 million, and a note above the table says when that isn't all of them. Encrypted columns and LZO
compression can't be read.

The footer of a panel has the facts about a file: what is in it, such as lines, rows or pages, and its type, size and line endings (LF, CRLF or CR).
For a folder it has the number of folders and files.

## Viewers

Each panel has a list of the viewers for its file. The last one used is the default for that type of file. Option-click a viewer to open the
file with it in a new tab.

- **Table** for CSV, spreadsheets, databases and lists of JSON objects
- **Files** for archives, with **Table** as a plain list
- **Tree** for JSON, YAML, TOML and other data and config files
- **Log** for logs, with levels, a chart and filters
- **Code** with colours, folding (from brackets, indentation or tags), search and line wrap
- **Formatted** for Markdown, **Web page** for HTML and saved pages, **Player** for video and sound
- **Notebook** for Jupyter, **Book** for EPUB, **3D** for models and **Font** for fonts
- **Slides** for PowerPoint and OpenDocument presentations, **Document** for Word, RTF and OpenDocument text
- **Picture**, **Pages** (PDF), **Plain text** and **Hex**, which takes any file. **Edit PDF** and **Edit bytes** change one

A tree is written the way its file is: JSON with its brackets and commas, YAML with its dashes, XML with its tags. Click a row
to fold it and to see its value and path in full. Alt-click folds all it holds. The arrow keys move
and fold, Cmd-G goes to the next match of a search. A tree holds up to 20 million values of a file of up to 1 GB, and lists
up to a million rows at once.

A picture zooms with a pinch, Cmd and the scroll wheel, or the buttons. Drag to move it, or drag the small map that shows while
it is larger than the panel. The arrow keys go to the next and previous picture in the folder, or move a zoomed one. 1 shows it in full size and Cmd-0 fits it to the panel. SVG files stay sharp and play their animations.

Text can be selected and copied in tables, trees, code, logs, PDF and web pages, Markdown and documents. Links open in the browser when clicked, and links to
other files open in AB+.

Slides are scaled to the panel, one after another, with a strip of small ones to jump. The arrow keys go from slide to
slide, and a button shows the speaker notes. Common charts are drawn from the values in the file; other charts are a box
with their title. Animations are left out. `.ppt` and `.odp` files are drawn more simply: a chart shows only when the file has
a PNG or JPEG picture of it, and numbered lists in `.ppt` files have bullets.

A Word document is one long sheet for each section, with a dashed line at a page break. Its header comes once at the top,
and notes and footer at the end. `.doc`, RTF and `.odt` files are shown more simply, without pictures and page headers.
Cmd-F marks all matches, and Cmd-G goes to the next. Documents and slides never run code or load anything from outside the
file, and their links open in the browser.

Pages, Numbers and Keynote files show the preview that Apple's apps put in them: a PDF in older files, and a picture of the first
page in newer ones. **Files** lists what is in them, and is all there is when they have no preview.

A notebook shows its text, formulas, code with colours, and the results saved in it: tables, pictures, colours of a terminal
and errors. AB+ never runs any of it, so a chart that is a program shows a note in its place.

A book opens where you left it. The contents are on the left, the arrow keys go from chapter to chapter, Space reads on, and
Cmd-F searches all chapters. Cmd-+ makes the text larger.

Drag a 3D model to turn it, scroll or pinch to zoom, and drag with the right button to move it. F, B, L, R and T look from the
front, back, left, right and top, H goes back to the start, W shows its edges, G the grid, U turns it upright or lays it down, and
Space plays its animation. The footer has its size, with the unit when the file says one. Models are
read by a process of their own, which can't reach the network, so a damaged one can't take AB+ down. Shapes packed with
Draco can't be read.

A font shows a sample that you can type over, or all its characters, which you can search by the character, its number
(`U+41`) or its name. The panel on the right has the sliders of a variable font, its OpenType features and what it says about itself.

### Details of a file

Cmd-I shows what is known about the open file in a panel on the right: its size, dates, permissions and, on macOS, the app and the
address it was downloaded with. Every fact can be copied.

- **Pictures**: size, colour space, depth and resolution, and what the camera noted, such as the lens, exposure and date (EXIF, IPTC and XMP).
  If a photo or a video has the place where it was taken, the panel says so at the top. "Show on a Map" opens the place on
  openstreetmap.org in the browser. Nothing is sent before that button is pressed.
- **Video and sound**: length, bit rate, tags and the cover, and the codec, size, frame rate, colours (with HDR), channels and language of each track.
- **PDF, Office files, OpenDocument and EPUB**: title, author, dates, program, and the number of pages or words where the file has it.
- **Programs and libraries** for macOS, Linux and Windows: kind, processors, and whether they are signed. The signature is not checked.
- **Text in the picture**: "Find Text" recognizes the text in a picture, or on a page of a PDF, also a scanned one. The text can be selected and
  copied, and its place is marked. macOS does this on the computer itself, without a network.
- **Checksums**: MD5, SHA-1 and SHA-256, computed when asked for.

Web pages open with scripts and content from other sites off. The strip above a page turns them on.

## Converting

Press the button with two arrows at the end of the toolbar, or Option-Cmd-S, and pick a type. Files in the side panel have "Convert…"
in their menu, and files in Finder "Convert with AB+…" once [its menu](#quick-look) is on. "Add files…" converts many at once.

| From | To |
|---|---|
| Tables, lists of JSON objects, logs | Excel, OpenDocument, CSV, TSV, PSV, Parquet, SQLite, SQL, JSON, JSON lines, YAML, TOML, XML, property lists, Markdown, HTML, Word, EPUB, PDF |
| Data and config files | JSON, YAML, TOML, XML, property lists. Flat settings can also become INI, `.env` or Java `.properties` files. INI allows one level of sections |
| Pictures, SVG | PNG, JPEG, HEIC, AVIF, WebP, GIF, TIFF, BMP, PGM, PPM, JPEG 2000, Photoshop, OpenEXR, TGA, Windows and Mac icons, PDF |
| PDF | a picture of each page, Word, OpenDocument text, RTF, text |
| Word, RTF, OpenDocument, books, notebooks, web pages, mail, Markdown, code and text | PDF, Word, OpenDocument, RTF, HTML, Markdown, EPUB, text. Notebooks also become scripts |
| Slides | PDF, a picture of each slide, HTML, Markdown and Word with the notes, text |
| Video | MP4 (H.264 or HEVC), QuickTime, GIF, or only its sound |
| Sound | AAC, Apple Lossless, WAV, AIFF, FLAC |
| 3D models | glTF, USDZ, OBJ, STL, 3MF, PLY, Collada |
| Fonts | TrueType or OpenType, WOFF, WOFF2 |
| Archives | ZIP, 7-Zip, TAR, and TAR with gzip, Zstandard, xz or bzip2 |
| SubRip, WebVTT, ASS and SSA subtitles | SubRip, WebVTT, text. ASS and SSA lose styling, drawings and positioning |

A new file never replaces another: it gets a number when its name is taken. It goes beside the original unless you choose a folder,
and it appears only once it is whole. When something could not be kept, the window says what. A table can be converted with only the rows
that its filter shows, in their order. Pictures and videos can be made smaller and lose their place and camera. Many files can
become one PDF.

A video is copied as it is when the new file can hold it, so nothing is lost. MP3, Opus, Matroska and WebM show up when
`ffmpeg` is installed, which also takes over videos that macOS can't read. WebP pictures keep every pixel, or get smaller when
Google's `cwebp` is installed. Everything stays on this Mac.

```sh
abp --convert pdf report.docx slides.pptx
abp --convert webp --size 1600 --quality 80 --strip --to small photos/*.heic
abp --convert csv --sheet People book.xlsx
abp --convert pdf --join scan-*.png          # one PDF
abp --convert types page.html                # what it can become
```

## Editing

Press the pencil in the toolbar, or Cmd-E, to edit a text file, source code, Markdown, a table in CSV or TSV, a picture or a PDF. Press it again to go back to
looking. Nothing moves when you do: text, code, PDFs and bytes look the same in both, at the same place and with the same folds. Cmd-S saves, and Cmd-Z and Shift-Cmd-Z undo and redo. Of any other file, the bytes can be edited.

**Text and code** keep their colours. New lines are indented like the rest of the file, and Cmd-F finds. Files can have up to 16 MB.

**Markdown** is edited as it looks: headings, bold, italic, strikethrough, code, links, lists, tasks, quotes, tables, pictures and lines. Pick
"Edit text" in the list of viewers to edit the file as it is written, and "Edit formatted" to come back. Edits go along, without saving first.

| To | Do this |
| --- | --- |
| Make a heading, a list, a quote, a task, code or a line | Type `# `, `- ` or `1. `, `> `, `[ ] `, ` ``` ` or `---` at the start |
| Make a table | Type its first row, such as `\| Name \| Size \|`, and press Return. Tab goes to the next cell, and Return to the one below |
| Bold, italic, struck out, code in a line | Cmd-B, Cmd-I, Shift-Cmd-X, Shift-Cmd-K, or type `**`, `*`, `~~` or `` ` `` around the words |
| Text, or a heading of level 1 to 6 | Option-Cmd-0, Option-Cmd-1 to 6 |
| Numbers, bullets, tasks, a quote | Shift-Cmd-7, 8 and 9, and Shift-Cmd-period |
| A link | Cmd-K. Cmd-click opens it |
| Move a list item in or out | Tab, Shift-Tab |
| A new line in the same paragraph | Shift-Return |
| Paste without formatting | Shift-Cmd-V |

Only the blocks that you change are written anew. Everything else keeps its exact text: the signs of lists, where lines wrap, link addresses
at the end, line endings. HTML, formulas, footnotes and front matter show as their source and can be edited there. Before a file is saved, its new text is
read again, and it has to say the same as what is on the screen. Files can have up to 1 MB. Pictures show when they are in the folder of the file or
below it. Those from the web are not loaded.

**Tables** are edited by their cells. Pick "Edit text" in the list of viewers to edit one as text.

| To | Do this |
| --- | --- |
| Change a cell | Type over it, or double-click it or press Return to edit what it has. Return and Tab go on to the next |
| Pick more cells | Shift-click, Shift with the arrows, Cmd-A, or click a row's number or a column's name |
| Copy, cut, paste, clear | Cmd-C, Cmd-X, Cmd-V, Delete. It works with spreadsheets, too |
| Add or delete rows and columns | Right-click, or the buttons in the toolbar |

Only the cells you change are written anew: the quotes, line endings and blank lines of the rest stay as they were. The encoding of a
file and its permissions stay, too. Tables can have up to 200 MB.

**Pictures and PDFs** are marked with the same bar of tools, which looks and works like that of [drawz](https://github.com/gkurt/drawz). A key
with a notch has more tools behind it: hold it and slide to one, right-click it, or turn the wheel over it. The size and the colour, with
its opacity, are changed in the same ways, and a double-click brings back the first one. The `+` beside the colours keeps one for later.
The numbers of a colour can be typed, stepped with the arrow keys or the wheel, by ten with Shift, or changed by dragging their letter. On
macOS, the eyedropper picks a colour from anywhere on the screen.
What only pictures or only PDFs have comes at the end, in a narrow panel behind a button.

| Keys | |
| --- | --- |
| V | Select. Drag a mark to move it, its handles to change it, and double-click text to write in it |
| P, H | Pen, highlighter |
| Shift-A, A, R, O | Line, arrow, rectangle, ellipse. Shift keeps them straight, square or round |
| T, K | Text, a picture from a file |
| D | Delete marks: click them, or drag across them |
| 1 to 7, `[` and `]` | The colours, a smaller and a larger size |
| The arrows, with Shift for more | Move the selected mark |
| Return, Cmd-D, Backspace | Edit, duplicate, delete the selected mark |
| Esc | Back to selecting |

A colour or a size goes to the selected mark, or else to the next one. The size of a line is in thousandths of the width of the picture or
page, so 4 looks the same on a photo and on a letter.

The highlighter follows text: start on a line, and it marks what selecting from there would, line by line. Beside text, or with Option (Alt)
held, it draws by hand. On macOS this also works on text in pictures and on scanned pages, which AB+ finds when the highlighter is first
used. That takes about a second.

**Pictures** in PNG, JPEG, TIFF, WebP, HEIC, GIF and BMP can also be cropped, rotated, flipped and resized. The tools are those of
[drawz](https://github.com/gkurt/drawz). What is drawn can be changed until the picture is rotated, flipped or resized, which makes it part
of the picture. Undo brings it back.

| Keys | |
| --- | --- |
| B, Shift-T, C, Shift-C | Brush, callout, counter, stamp |
| M, Shift-R, Shift-K, E | Blur, spotlight, magnifier, eraser |
| X, then Return or Esc | Crop, or not |
| Cmd-L, Cmd-R | Rotate left or right |
| Shift-H, Shift-V | Flip horizontally or vertically |
| I | Resize |
| Pinch, or Cmd with the wheel; Cmd-plus and Cmd-minus | Zoom |
| 0, Cmd-0 | The whole picture, its actual size |
| Two fingers, the wheel, or Space and a drag | Move the view |

Saving keeps the format, the colour profile, the resolution, transparency and facts such as the date and the place. Pixels that were not
drawn on keep their exact values in PNG, TIFF, BMP and opaque WebP files. JPEG and HEIC are compressed again, except when a photo is
only rotated or flipped, which changes no pixels. WebP is written without loss, so the file can get larger, and a GIF has up to 256
colours. Drawing on a photo leaves out its HDR and depth data. Pictures of up to 64 megapixels can be edited. Animations, files with
many pages, RAW, Photoshop, AVIF, CMYK and HDR pictures can't, but a copy as PNG can.

**PDFs** can also get marks on their text, notes, and a picture of a signature. Their forms can be filled in and their pages arranged.

| Keys | |
| --- | --- |
| V | Also selects text and fills in form fields |
| L, U, S | Highlight, underline or strike out text. H does the first with text that is selected |
| N | A note |
| G | Place a signature |

Marks are annotations, which other programs show and can change. Those that another program made can be moved and removed. They can get another
size and colour when AB+ can draw all of them, but not with dashes, clouds or other ends of lines, for example.

"Show the pages" opens a list of the pages. Drag them to another place, or duplicate, rotate and delete them. Drop PDFs or pictures between
them to insert these. "Extract" puts the chosen pages into a new PDF beside the file, and "Split" makes a new PDF of each part.

A signature is drawn or taken from a picture. It is a picture on the page, not a digital signature with a certificate. It is kept, in
`signature.png` beside the settings, only with "Keep for next time". Saving a PDF that has a digital signature asks first, because
programs will then report it as altered.

Saving adds the changes at the end of the file and leaves the rest as it was, so the data of deleted pages and removed marks stays in the
file. Pages extracted to a new PDF don't have it. A new PDF keeps fields, layers, page labels and the title, but not the outline.
Protected PDFs can't be edited, and neither can damaged ones whose table of contents is wrong. Fields of the XFA kind, passwords and
digital signature fields can't be filled in, and calculations of a form don't run. Text can have the letters of the Inter font: Latin,
Greek and Cyrillic, but not Arabic, Chinese, Japanese or emoji.

**Bytes** of any file up to 64 MB can be edited with "Edit bytes" in the list of viewers, or with the pencil in the **Hex** viewer. Type hex
digits, or click the characters on the right (or press Tab) and type text. Typing changes bytes in place. Turn on "Insert" to add and remove
them. Changed bytes are orange until they are saved. Cmd-F finds text, bytes such as `ff d8`, or goes to a place such as `@1f0`. The line at the
bottom has the numbers that start at the chosen byte.

A dot in the tab marks unsaved edits, and AB+ asks before they would be lost. When another program changes the file meanwhile, your
edits stay, and saving asks which of the two to keep. Files in archives can't be edited. Of compressed files, and of text that is not in
UTF-8 or UTF-16, only the bytes can be edited.

**Save As…** (Shift-Cmd-S, Ctrl-Shift-S on Linux) saves the current edits under a new name and continues editing that file. Choose an
unused name. Choosing the original path runs the usual Save checks. The format stays the same, even if the extension changes.
Use Convert to change formats.

When a save conflicts with changes on disk, **Compare** opens a separate tab. **On Disk** follows the file. **My Edits** shows
a snapshot from when you pressed Compare. AB+ keeps the snapshot in a private temporary folder until the comparison closes.
Choose **Back to Editor** to continue editing and save again. **Save As…** in the conflict dialog keeps both versions.

## Comparing

Press Shift-Cmd-D and pick a second file to see what differs from the open one. With two files beside each other in one tab, it compares
those. Files in the side panel have "Compare with…" in their menu, two files in Finder have "Compare in AB+" once
[its menu](#quick-look) is on, and in a terminal it is `abp --compare old.csv new.csv`.

| Files | How they are compared |
|---|---|
| Tables | By rows and cells. Rows are matched by the first column that names each of them, by another one, or by position. The types can differ: a CSV file with a workbook, for example |
| Data and config files | By their values, so the order of names and the type of file don't matter: JSON with YAML, for example |
| Pictures | Side by side with one zoom, faded into each other, or with what differs in red |
| Documents, PDFs, books, slides, web pages | By their words |
| Archives | By their files and what is in them |
| Two folders | By which files differ, are missing or are new. Double-click one to see what differs in it |
| Code and text | Line by line, with the words that differ |
| Everything else | By their bytes |

Most files can also be compared as text or bytes; pick that under the names. The arrows, or N and Shift-N, go to the next and previous
difference. The comparison of two files follows both when they change on disk. Nothing is ever changed in them.

For folders, use File > Compare Folders…, "Compare with…" in the menu of a folder in the side panel, two folders in Finder, or
`abp --compare old new`. Files of the same size are read to the end, so a change that keeps the size and the date is found too. The list
fills while that goes on. A folder that only one side has is one row. Links are compared by where they lead. Files that are only in
iCloud and what can't be read are marked "?" and not compared. `.git` folders and `.DS_Store` files are left out. Folders are not
watched: the round arrow compares them again. Together they can have up to 500,000 files.

## Searching

Option-Cmd-F opens the search page. So do the button beside the folder's name in the side panel, "Search in This Folder…" in the menu of a
folder, and the page of a new tab. It finds text in the files of the folder, files by their names, and the Git repositories on the disk
by their names, folders, branches and owners. **Everything** shows all three, with the first five files and repositories. A click on a heading,
or the buttons above, show only one of them.

**Smart Folders** save a search and list each matching file once. Click **+** beside Smart Folders to search under the folder
in the side panel. To start in another folder, choose **Search in This Folder…** there and click **New Smart Folder…**
under Everything or Text in files. Choose the rules, enter a name and click **Save Smart Folder**.

- Leave the text empty to match by name, type, size or date without reading file contents. For example, choose **Pictures**,
  **Created** and 7 days for recent pictures, or enter 500 in **Min MB** for files of at least 500 MB. Both size bounds
  are inclusive, in decimal MB. Each day covers 24 hours back from the time of the search.
- Enter text to search inside the matching files. On macOS, **Recognize text** also reads pictures and scans PDF pages with
  at most 200 characters of embedded text, up to page 50. This can take longer.
- Open a saved search from the side panel. It checks again while visible, roughly 30 seconds after finishing a search
  (five minutes with text recognition), and when the top folder changes. Use **Search again** to refresh immediately.
- Change its name or rules and click **Update Smart Folder** to save the changes. **Remove** forgets the search.
  The files stay where they are. Opening a result opens the original.

Text is searched in these:

| Files | Where a result is |
|---|---|
| Text, code, logs and data | Its line. Data that writes characters in codes, and binary property lists, are searched by their values too |
| PDF and Pages | The page |
| Word, RTF, OpenDocument text, mail, saved web pages | The paragraph, or the subject, sender and so on of a mail |
| PowerPoint and OpenDocument presentations, with their notes | The slide |
| EPUB and Jupyter notebooks | The chapter, or the cell |
| CSV, Excel, OpenDocument spreadsheets, SQLite, Parquet | The sheet or table, row and column. Names of columns count too |
| ZIP, TAR, 7-Zip, RAR, JAR and the like | The text file in it, and its line |
| Text and tables in gzip, zstd and xz | As in the file itself |

Text and code come first, and the rest follows while the results already show. A click opens the file at that place, with the text in its find
field, and Option- or Cmd-click opens it in a tab that stays. The up and down arrows and Return do that from the field, and the left and
right arrows fold a file in the list.

- **Aa** matches capitals, **Word** only whole words, and **.\*** takes a regular expression, in the syntax of Rust's
  [regex](https://docs.rs/regex/latest/regex/#syntax). A match never goes over the end of a line.
- The list of names takes endings (`rs, md`), patterns (`*.test.ts`, `src/**`) and, after a `!`, what to leave out (`!tests`).
- Hidden files, what `.gitignore` names, and folders such as `node_modules` and `target` are left out until you turn on **Hidden files** and
  **Ignored files**. `.git` folders are always left out.
- Links are not followed, and other disks are not searched. Documents, Desktop, Downloads and other folders that macOS protects are searched
  only from within them. The page says when it leaves some out.
- The footer counts what was not searched: files that are protected, can't be read, are only in iCloud (they are not downloaded), or are too
  large. That is over 4 GB for text, and 256 MB for everything else, also once it is unpacked.
- The list ends at 20,000 results, with up to 1,000 of one file.

In a terminal, `abp --search` prints every result as `path:place: text`. It returns 0 when there are some and 1 when there are none:

```sh
abp --search "unpaid invoice" ~/Work
abp --search --regex --only "rs, !tests" 'fn \w+_file' .
```

The other options are `--case`, `--words`, `--hidden`, `--ignored` and `--kind text|documents|tables|archives`.

## Logs

Each entry has its line number, time, level and message. Lines that belong to it, such as a stack trace, open with a click,
and so do the fields of a JSON entry. The buttons at the top show only errors, warnings and so on, with how many there are.
The chart shows when entries were written, and a click on a bar goes there. E and Shift-E go to the next and previous error.

"Follow" stays at the end while more is written. Of a log over 1 GB, only the last 1 GB is shown.

## Menu bar

AB+ has an icon in the menu bar with recent files, favorites and commands to open more. Drop files on it to open them. While it is
there, AB+ keeps running when its last window is closed. Settings has a switch to hide it, and AB+ then quits with its last window.

## Dialogs of other apps

**Experimental**, only on macOS, and off until you turn on "Choose files for other apps in AB+" in Settings. When another app then shows a dialog
to open or save a file, a window of AB+ opens over it, with the side panel, the search and the viewers. The strip at its bottom names the
app that asks:

- **Choose**, Return or a double click gives the file to the dialog and presses its button.
- For a dialog that saves, **Use this folder** takes it to the folder that is selected. The name and the "Save" button stay with you, so
  AB+ never replaces a file there.
- **Use the normal dialog** or Escape closes the window for this one dialog. So does closing the window.
- **Always use the normal dialog in …** leaves an app out. Settings lists these apps, and can take them back.

It needs the Accessibility permission, which only you can give, in System Settings. With it, AB+ reads whether a window of the app in front is a
file dialog, where it is, and the name of that app. In the dialog it finds the fields and buttons, enters the path with Shift-Cmd-G and presses the button. Without the
permission, or with the setting off, nothing is watched. macOS takes the permission back when an app with no certificate is updated, as it does with
[full access](#settings).

What it can't do:

- Choose several files. An app doesn't say from outside whether its dialog takes several, so use the normal dialog for that.
- See which files an app wants. The dialog of macOS takes any path that is entered, also a type that it shows in grey, or a file where the app asks
  for a folder. The app then says what is wrong with it. If the dialog refuses, the strip says so, and the dialog stays open.
- Work in apps that draw their own dialogs, or for a dialog that was open before AB+ started, until its app comes to the front again.
- Open over an app in full screen. macOS then goes to the desktop for the choice, and back.
- Work while AB+ isn't running. With its icon in the menu bar it keeps running without a window.

## Git repositories

When the side panel's folder is in a Git repository, a row under its name shows the branch, how many commits there are to push
and to pull, and how many files have changed. Files in the tree show M (changed), N (new), D (deleted) or R (moved).
Click the row, or press Shift-Cmd-G, to open the repository in a tab:

- **Changes** has staged, changed and new files with what changed in them. Stage a file with its plus button or Space, or select line
  numbers in the change and stage only those lines. Write a message below and commit, amend, or commit and push.
- **History** draws which commit comes from which, for this branch or for all. From a commit you can start a branch or a tag, check it
  out, cherry-pick or revert it. The last commit can be undone while nobody else has it.
- **Branches** can be switched to, made, renamed, merged and deleted.
- **Worktrees** are more folders of the same repository, each with a branch of its own. Add one, open it here or in a new window, or
  remove it.
- **Stashes** hold changes that were put aside, and bring them back.

Fetch, Pull and Push are at the top. When both sides have new commits, Pull asks whether to merge or rebase. During a merge or
rebase, conflicts are listed first, with buttons to take one side, continue or stop. Right-click a row for everything it can do.

The view follows what happens on disk. What would lose work asks first. A file whose changes are discarded goes to the Trash as it was. AB+ never force-pushes.

Looking at a repository runs none of its programs. Changing one can need them, such as a hook that checks each commit, so AB+ asks
once for each repository whether they may run.

AB+ uses the `git` that Homebrew, MacPorts or Apple's tools installed.

## Archives

Click a file in an archive to open it in a new tab, in the viewer for its type. An archive in an archive opens the same way.
The footer says which archive a file is from. Folders fold, and Cmd-F finds files by name.

Only the file that you open is unpacked, read-only, into a private folder that goes when AB+ quits. A name in an archive can't
make it go anywhere else, and links are not followed. AB+ doesn't unpack files over 1 GB, files over 17 MB that grow more
than 200 times, or files with a password. macOS has to unpack all of a 7-Zip or RAR archive to list it, and only what is in its first 1 GB is
listed.

## Quick Look

Right-click files or folders in Finder and pick "Open in AB+" or "Convert with AB+…". Two files or two folders have "Compare in AB+". A file in a Git repository also has "Show Repository in AB+". macOS
leaves this off at first: press "Turn on…" under "Menu bar and Finder" in Settings, and turn on AB+ in the list that opens.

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

This is about macOS. On Linux what plays depends on the plugins of GStreamer, and VP8 plays like the rest.

macOS decodes everything, and AB+ reads the containers that it can't. For MKV, WebM and AVI these codecs play:

- Video: H.264, HEVC, VP9, AV1 (on Macs that have a decoder for it), MPEG-4 without B-frames, MPEG-1, MPEG-2, ProRes, Motion JPEG and DV
- Sound: AAC, MP3, MP2, Opus, Vorbis (on newer versions of macOS), FLAC, Apple Lossless, Dolby Digital, Dolby Digital Plus, PCM, A-law and µ-law

WebM files with VP8 open in WebKit's player, with its own buttons. Other codecs, such as DivX 3, Windows Media, Theora and
most Xvid files (they have B-frames), get a message with the codec's name. If only the sound can't play, the picture does
and the footer says so. The file's default sound plays first.

The button with three dots has the rest:

- **Subtitles** in MKV, WebM and MP4 (SubRip, ASS, WebVTT and timed text), and from files beside the video with its name, such as `film.srt` or
  `film.en.ass`. Add another file from the menu or drop it on the picture. Adjust timing and choose from four sizes.
  [libass](https://github.com/libass/libass) draws ASS and SSA with fonts attached to the MKV, colours, outlines, positioning,
  animation and karaoke. SRT and WebVTT keep bold, italic and underlined text. FFmpeg decodes PGS, VobSub and DVB bitmap tracks.
  Separate Blu-ray `.sup` files and DVD `.idx`/`.sub` pairs work too. For a pair with several languages, AB+ reads the first one.
  The Mac app includes the renderer and decoders. They don't require a separate FFmpeg installation.
- **Sound track**, if there are several.
- **Chapters**, which are also marks on the timeline.
- **Speed**, from 0.25 to 3 times, at the same pitch.
- **Repeat** everything, or a part from one place to another.
- **Save** the picture on screen as PNG beside the video, or copy it.

| Key | |
| --- | --- |
| Space or K | Play or pause |
| Left, Right | 5 seconds back or forward, or 10 with Shift |
| `,` and `.` | One picture back or forward |
| `<` and `>` | Slower or faster |
| Page Up, Page Down | The previous or next chapter |
| Up, Down, M | Louder, quieter, mute |
| C | Subtitles on or off |
| Z, X | Subtitles 0.1 seconds earlier or later |
| A | The next sound track |
| B | The start of a part to repeat, then its end, then no part |
| L | Repeat everything |
| S | Save the picture |

The volume, whether subtitles show, their size and their language are saved. A video of 10 minutes or more goes on where it was left.
WebKit's player for VP8 has none of this.

The buttons beside Play, or P and N, go to the previous and next video or sound in the folder. If one is playing, the next one starts automatically.

A large MKV takes a few seconds to open, as every frame is looked up first.

## Tabs, windows and panels

| Do this | To get this |
|---|---|
| Click a file or folder in the side panel | It opens in a temporary tab with an italic name. The next opened file replaces it |
| Double-click it, or that tab, or edit the file | The tab is kept |
| Option-click it, or drop it on the strip of tabs | A new tab |
| Drop a file or folder on a panel | It opens in that panel |
| Drag it, or a tab, to the edge of a panel | A split |
| Drag a tab out of the window | A new window |
| Drag a tab to another window's strip | The tab moves there |

Settings, repositories and comparisons are also tabs. A tab has the icon of its file's type, or of its page. A tab with several panels shows
all their names, as in "Downloads | Home", if there is enough space.

A drag to another program ends when that program answers. If it never does, macOS refuses all further drags out of AB+, and a message says so. Restart that program or AB+.

Cmd-T and Cmd-W open and close tabs, and Shift-Cmd-T reopens the last closed one. Closing a tab returns to the one viewed before it. After the last tab, the page of a new tab fills the window, without the strip of tabs. Option-Left and
Option-Right go back and forward between the files that a panel has shown. Cmd-N opens a window, Cmd-Shift-[ and Cmd-Shift-] go through the tabs, and Cmd-Shift-W
closes a panel. The View menu can merge all windows.

Right-click a tab for the commands of its file, and to close other tabs or move it to a new window. In a tab with several panels, the menu is for
the name that was clicked.

A new tab has buttons to open a file and to search, and the recent files. The button on a row removes it from the list, and "Clear all" empties the list.

A tab can be dropped on Finder or another app, which receives the file. Rows of the file tree work the
same way. A tab dropped on the desktop, or where files are not accepted, opens in a new window.

The buttons at the right of the tabs are for the file in the selected panel: save, edit, convert, open in another app, maximize (M or Shift-Cmd-M)
and full screen (F or Shift-Cmd-F). F and M work while no text is being edited and the side panel is not in use. In the player, M mutes the sound. Escape goes back.

F1 or Shift-Cmd-P opens the command menu, which has every command of the app and the viewers and apps for the open file. The commands used last
come first. What is typed first says what it finds:

| Typed | Finds |
|---|---|
| Words | Commands. Under them, the menu offers to look for files or text with these words |
| `-` and words | Files in the side panel's folder, by letters of their name or path, recent files first. Cmd-P opens the menu like this. `- ~/` and a whole path opens any file |
| `?` | Help |

Tabs, splits and windows are restored at the next start, unless this is turned off in Settings. The search for
files leaves out build output such as `node_modules`.

When a file changes on disk, it is reloaded with the same search, order, folds and position. A log that is scrolled to its end stays at
the end. Playing media are not reloaded.

## Side panel

Favorites sit above the folder tree. Add one from the menu of a row, or by dragging it there.
Above the tree is the name of its folder, with a menu of the folders around it, and over that the path to it: click a part of it to go
there. Files and folders have the same path above them. The arrow before a path goes back to the folder or file that was there before.

Click a folder to expand or collapse it in the tree. Double-click it to show its contents as a grid on the right. A single click does that, too,
when no file or folder is open. A click on the vertical line beside the contents of a folder collapses it. In the grid, a click selects and a double click opens the file or folder in the same panel. The back button or the
path returns to the folder. Option-double-click opens a new tab. The arrow keys, Return and Cmd-Up work, too. In the tree, the up and
down keys also show the selected file in the panel, and typing goes to the name that starts with those letters. They show at the top, with how many names have them. The same letter again goes to
the next one. The list of repositories has the same keys. Pictures, films, PDFs and
documents have previews.

Several files and folders can be selected, in the tree and in the grid:

| Do this | To get this |
|---|---|
| Cmd-click a row (Ctrl-click on Linux and Windows) | It is added to the selection, or removed from it. A folder is not opened or expanded |
| Shift-click a row, or press Shift with the arrow keys | Everything up to there is selected |
| Press the mouse on an icon in the tree and drag up or down | The rows that the pointer passes are selected. With Cmd or Shift they are added |
| Cmd-A | Everything in the list is selected |
| Escape | Only the last one stays selected |

Commands, keys and drags then apply to all of them: open in new tabs, copy, move to the Trash, delete, add to the favorites, convert, compare two, and
copy the paths or names. Return opens each in a tab, up to 30 at once. A right-click or a drag on a row that is not selected applies to that row alone. A selected folder
takes along what is in it.

Drop a folder on the tree to show it there.

Folders that hold only another folder share a row. Click one of the names to open that folder by itself; closing it puts the row back. When
they don't all fit, the first ones become "…", and the tooltip has them all.
Folders have an icon for what they are for, such as source code, tests or pictures. An orange mark is a Git repository, and a click on it
shows the repository. Empty folders say so. Hidden files, which Settings can show,
have a paler name. In your home folder and Library, folders get no Git mark, because macOS would ask before AB+ may look into them.

Right-click a file or folder for its commands. Files of a repository on GitHub, GitLab or Bitbucket have a command that opens their page there.
Hold Option for other commands in the same menu:

| Command | With Option |
|---|---|
| Open in New Tab | Open in New Window |
| Copy (Cmd-C) | Copy Path |
| Paste (Cmd-V), with the name of what is pasted | Move it here (Option-Cmd-V) |
| Copy Path | Copy Name |
| Move to Trash (Cmd-Delete) | Delete Immediately (Option-Cmd-Delete), which asks first |

While files are copied, moved or deleted, the bottom of the side panel shows the progress, and files being removed are pale.

Copying works with Finder both ways, and never replaces a file: the new one is called "copy". For files copied in another app, the menu says
only how many there are until macOS allows access to the clipboard.

**Repositories** lists the Git repositories in your home folder, the most recently used first. They are grouped by the owner of the remote called
origin, and owners with one repository are together under "Other". Click a group to fold it. The pictures of owners on GitHub are downloaded from
github.com once a month. Click a repository to open it. Double-click it, or click the folder at the end of its row, to
show its files. The number beside a name is the count of its other worktrees, and a click lists them. The search runs in the background when the
list is opened, and the results are saved. Desktop, Documents, Downloads, Movies, Music and Pictures are left out unless AB+ has full access.

Cmd-B hides the panel and Cmd-Shift-O opens a folder. The buttons at the top open the settings and switch between
the light and the dark [theme](#themes) (Shift-Cmd-L).

## Open in

The app button at the right of the tabs opens the file in the app used last for its type. Its arrow lists more apps, the installed
terminals (which open in the file's folder) and Finder. Cmd-Shift-E uses the last app, Cmd-Ctrl-T the last terminal.
Claude opens a new Claude Code session in the file's repository or folder, with the file attached.

## Settings

Settings (Cmd-,) open in a tab. Long lists have pages of their own, which a card opens: the default apps, the keys and tips, and the apps that
keep their normal dialog. The arrow at the top, "Settings" beside it, or Escape goes back.

"Default apps" can make AB+ the default app for all the types it lists, or for one group of them. The previous app of
each type is saved, so "Restore previous apps" can undo it. HTML is left out, because on macOS its default app is tied to the
default browser. Types that already open in AB+ have a check.

"Allow full access…" opens the page of System Settings where you can let AB+ read every file, so that macOS stops asking
for each folder. Choose Full Disk Access there, press + under the list and pick AB+ in Applications, then quit AB+ and open it again. macOS takes this back when an app with no certificate is updated. To keep it, build with one of yours:
`ABP_SIGN="Apple Development" ./bundle.sh`.

Settings are kept in `~/Library/Application Support/AB+/settings.txt`.

### Themes

| Theme | |
|---|---|
| System | Light or dark, as the system is |
| Light, Dark | Grey, with blue |
| Blood | Dark: arterial red on almost black |
| Plasma | Light: the straw yellow of plasma |
| Serum | Light: pale and clinical, with teal |
| Drug | Dark: neon pink and cyan on violet |
| Virus | Dark: toxic green, with magenta |
| Vein | Dark: blue |
| Marrow | Dark: bone on warm brown |
| Platelet | Light: the violet of a stain |
| Donor | Light: red on white |

Choose one in Settings, or type "theme" in the command menu (F1). It applies to all windows at once. With System, Settings also asks which theme
to show while the system is light and which while it is dark. The button in the side panel and Shift-Cmd-L switch between the light and the
dark theme that were used last.

Themes colour the app, code, Markdown, notebooks and the text of books. Web pages, PDFs, pictures, slides and documents keep their own colours.
Previews in Finder are light or dark, as the system is. From Blood to Donor, deleted lines are orange-red and added ones teal, which also differ
for people who don't see red and green apart.

## Updates

Once a day AB+ asks github.com for its newest version. The request says nothing about you or your files, and Settings has a switch to turn it
off. "Check for Updates…" in the app's menu asks right away. A new version shows in a line at the bottom of the window, with buttons to
read what is new, to install it, or to skip it. Nothing is installed by itself.

"Install and restart" downloads the new version, asks about edits that are not saved, and brings the tabs back. It is refused unless it is newer,
made for this kind of computer, signed with the key of AB+'s releases, and signed by the same developer as the app that runs. If the download breaks off
or the new version doesn't start, the old one stays.

Only the releases on GitHub update themselves, and only in the Applications folder. Settings says why a copy doesn't.

## Layout

- `core/` is the Blood library. `open.blood` recognises formats, `delimited.blood` is CSV,
  `archive.blood` lists and unpacks archives,
  `formats.blood` and `workbook.blood` are the other readers, `tree*.blood` read data and config files
  as a flat list of keys and values (`src/data.rs` draws it), `parquet*.blood` read Parquet files page by page,
  `office*.blood` turn Word and PowerPoint files into HTML (`src/office.rs` shows it), and so do `odp.blood` and `ppt.blood`,
  `xls.blood` and `ods.blood` read spreadsheets, and `ole.blood` the container of `.xls`, `.ppt` and `.doc`,
  `matroska.blood` and `avi.blood` find the frames of a film, `movie.blood` lists them as an MP4 for macOS,
  `query.blood` filters and sorts, and `abi.blood` holds the C functions the window calls.
- `src/` is the Rune window. `core.rs` binds the library, which `build.rs` compiles.
  `window.rs` and `tabs.rs` are windows and tabs, `pane.rs` is one open file, and `viewer.rs` says which viewers suit it.
  `archive.rs`, `code.rs`, `data.rs`, `logs.rs`, `picture.rs`, `pdf.rs`, `web.rs`, `office.rs`, `media.rs` and `repo.rs` are the
  viewers that draw themselves. `git.rs` reads repositories and `git/ops.rs` changes them. `menubar.rs` is the icon in the menu bar. `side.rs`, `files.rs` and `checkouts.rs` are the side
  panel, `folder.rs` is the grid, `fileops.rs` copies, moves and deletes files, `convert.rs` and `convert/` turn files into other types, `openin.rs` is "Open in", `theme.rs` has the themes, and `settings.rs` holds the settings and default apps. The `.m` files talk to macOS.
- `src/system.rs` and `src/system/` hold what differs between systems, and `linux.rs` and `windows.rs` in the folder of a viewer are its side of them.
- `src/edit/rich.rs` is the editor for Markdown, and `src/rich/` its page.
- `linux/` builds and tests in a container, and `windows/` builds for Windows on a Mac.
- `quicklook/` is the Quick Look extension, in Objective-C on the same Blood library. `finder/` is the one for Finder's menu.
- `icon/AppIcon.icon` is the icon, which Icon Composer can edit. `icon/build.sh` compiles it (this needs the full Xcode).
- `src/media/gst.rs` asks GStreamer about a film, `src/picture/plain.rs` and the files beside it read and write pictures, and `src/office/plain.rs`
  reads old documents, all of them where macOS's frameworks are missing.
- `samples/` has one small file for each format. The tests read them.

To add a format, recognise it in `open.blood`, return a `Doc` from a reader (`Grid` builds a table), and add a sample.
For a preview in Finder, add its type to `quicklook/Info.plist`.

## Tests

```sh
(cd core && blood test)
cargo test --release
./convert.sh          # every sample to every type
```

The `tooling` feature turns on Rune's headless flags:

```sh
cargo run --release --features tooling -- --snap out.png --settle -- samples/people.csv
```

## Demo folder

For screenshots, videos and tests by hand there is the home folder of an invented person, with a file of nearly every format, repositories, a large log and
a story that they all tell. Nothing in it is personal or downloaded.

```sh
demo/make.sh      # writes it, in some minutes, to /Users/Shared/AB+ Demo/maya
demo/check.sh     # looks in all of it for your name, real addresses and keys
demo/open.sh      # starts AB+ in it
```

[demo/README.md](demo/README.md) has the story, a map and a list of scenes to record.

## Signed builds on GitHub

```sh
gh workflow run build.yml            # builds and signs main
gh run download --name AB+           # gets AB+.zip once the run is done
```

The app is signed with a Developer ID and notarized by Apple, so it opens on other Macs. These builds don't update themselves.

## Releases

Give `Cargo.toml` the new version, write what is new under its number in `CHANGELOG.md`, and get both to `main`. Then:

```sh
gh workflow run release.yml          # builds and signs main, and drafts a release
```

Read the draft on GitHub and publish it. AB+ finds only what is published. `release/try.py` tries updating on this Mac, with copies of the
app, a key and a server of its own.

## Credits

The file icons and the look of the file tree come from [Pierre's trees](https://trees.software), under the Apache License 2.0. See
`icon/PIERRE-LICENSE.md` for the licence and what was changed.

The picture editor is made with [drawz](https://github.com/gkurt/drawz), under the MIT License. The icons of the drawing tools are those of drawz
and [Lucide](https://lucide.dev), under the ISC License. `src/draw/page/LICENSES.txt` has its
licence, and those of the libraries and the font that come with it.

The page of the Markdown editor is made with [ProseMirror](https://prosemirror.net), under the MIT License. `src/rich/page/LICENSES.txt` has the licences
of its parts.

On Linux and Windows, [hayro](https://github.com/LaurenzV/hayro) draws PDFs, under the MIT License or the Apache License 2.0. The fonts in it, for PDFs
without their own, are those of PDFium, under the BSD License. The names of characters come from Unicode through
[unicode_names2](https://github.com/progval/unicode_names2), under the MIT License or the Apache License 2.0, and the Unicode License.
