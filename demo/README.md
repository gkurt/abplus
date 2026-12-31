# The demo folder

`demo/make.sh` writes the home folder of somebody who doesn't exist, for tests, screenshots and videos. Nothing in it is about a real
person, and no picture, font or piece of music in it belongs to somebody else. AB+ takes its home folder from `HOME` and its settings from
`ABP_SETTINGS`, so `demo/open.sh` shows this folder, its favorites, its recent files and its repositories in place of yours.

```sh
demo/make.sh                          # writes "/Users/Shared/AB+ Demo/maya"; elsewhere $TMPDIR/abplus-demo/maya
demo/make.sh --today "$(date +%F)"    # the same story, ending this week, so that AB+ says "2 days ago"
demo/check.sh --forbid "my employer"  # looks for your name in all of it, also inside archives and Git objects
demo/open.sh                          # starts AB+ in it; ABP=path/to/abp names another program
demo/open.sh "Desktop/This week.md"   # with a file
demo/grow.sh --trouble                # lets the large log grow, with errors now and then
```

It takes about 250 MB. Most of the time goes into the frames of the films, so `--no-films` is much faster: about two minutes, and three to five times as long with them.

It needs Python 3.12 or newer and Git. The packages in `requirements.txt` go into `demo/.venv`, from PyPI. `ffmpeg` makes the films and packs the
music; without it the films are missing. A few kinds of files need other programs: `.doc` and USDZ those of macOS, 7-Zip `bsdtar`, and `.zst` files `zstd`.

Everything is made by the scripts in `maker/`: most photos from height fields, maps from the same islands, music from numbers. The same command
makes the same files again, apart from the details that ffmpeg and macOS's own programs decide. The output is not in Git.

## The story

**Maya Halvorsen** draws maps. Maya has a studio, **Ternhollow**, in Port Averil, the largest town of the Skerrow Isles. The isles, their towns,
gauges and ferries are invented too. The story ends on Friday, 18 December 2026.

| Who | |
|---|---|
| Maya Halvorsen | Founded the studio, draws, writes the invoices |
| Jonas Adeyemi | Programs, and answers the phone at night |
| Priya Raman | Draws maps, since February 2025. Made the typeface |
| Tomás Echeverri | Draws the birds of the atlas, from far away |
| Hana Kobayashi | Skerrow Ferries, the best customer |
| Ingrid Solheim | Harbour master of Port Averil |
| Amara Nwosu, Walter Oyelaran, Colm Rafferty | The observatory, the walking holidays, the library |
| Runa, Idris, Granddad | Family |

Four things happen, and their files agree with each other:

1. **The invoice.** On 25 November Maya bills Skerrow Ferries for 10.5 days. Hana adds up the hours: 76, which is 9.5 days. On the 27th a corrected
   `INV-2026-041` goes out over €7,368.00. It is in both PDFs in Downloads, the mails, the list of hours, the lists of invoices before and after,
   and the workbook.
2. **The night of 12 November.** The tide gauge at Kelda Point gets a new battery and its clock is a day ahead. From 02:14 to 03:02 1,284 requests fail,
   and three people get a false alarm. It is in the log, the worker's JSON lines, the readings (marked `clock`), the review with a diagram,
   the mail to the three, and the repository `tidewatch` (`v2.3.1`).
3. **The storm of 5 December.** The sea at Kelda Point stands about a metre too high. It is in the readings, the database, the log, a notebook,
   the screenshot on the Desktop, a report of ten pages, and the harbour master's answer.
4. **The atlas.** 96 pages for next summer: maps for day and night, three covers, a talk, an agreement in two versions, and the repository
   `skerrow-atlas`, which is in the middle of a merge.

## Where things are

```
Desktop/        This week.md, atlas covers, a receipt, a screenshot of the storm
Documents/
  Books/        The Lamplighter's Year.epub
  Forms/        a form to fill in
  Health/ Home/ Letters/ Notes/ Taxes/ Travel/
  Studio/       Brand, Contracts, Finance, Invoices, Mail, Meetings, People, Projects, Proposals, Reports, Suppliers, Talks
Downloads/      invoice.pdf and invoice (1).pdf, archives in archives, saved pages
Movies/         The Long Way to Kelda.mkv: two sound tracks, chapters, subtitles
Music/          two records, field recordings, a playlist
Pictures/       Lofoten, Kelda Point, Namib, Dolomites, an autumn walk, Port Averil
Projects/
  tidewatch, tidewatch-dark-mode     the service, and a second worktree of it
  skerrow-atlas                      a merge with a conflict
  ternhollow-site, ternhollow-sans, harbour-data
  tide-analysis                      210,000 rows as CSV, Parquet and SQLite, two notebooks
  tidewatch-logs                     a log of 50 MB and others
  models                             3D models in nine formats
```

The photos of Lofoten, the Namib and the Dolomites have places on the real Earth. Those of the isles are in the open Atlantic, so take one of
the first for "Show on a Map".

The repositories have addresses such as `https://git.ternhollow.example/…`. Maya's `.gitconfig` leads those to folders in
`.local/share/git-server`, so Fetch, Pull and Push work without a network. That has the full path of the folder in it, and so does the second
worktree: make the folder again where you want it, and don't move it.

## Scenes

Start each one with `demo/open.sh`, light or dark (Shift-Cmd-L). Start comparisons in AB+ itself: on a Mac `abp --compare` hands them to the AB+ that is
installed, with your own settings. Make the folder again before a recording if the last one changed it.

| | Scene | Open | It shows |
|---:|---|---|---|
| 1 | One window for everything | `Desktop`, then the arrow keys | A Markdown list, a PNG and a photo, one after another |
| 2 | 210,000 rows | `Projects/tide-analysis/data/readings.csv` | It opens at once. Sort by `surge_m`, filter for `clock` |
| 3 | The bad night | `Projects/tidewatch-logs/tidewatch-api.log` | The red bar on 12 November, E for the next error, a stack trace that opens. Then `demo/grow.sh --trouble` with Follow |
| 4 | What does the invoice say? | Compare `Downloads/invoice.pdf` with `invoice (1).pdf`, then the two lists `Invoices 2026…csv` in `Documents/Studio/Invoices` | Words and cells that differ |
| 5 | A contract | `Documents/Studio/Contracts/Skerrow Ferries, agreement 2027.pdf` | Highlight a clause, then sign page 3 |
| 6 | A form | `Documents/Forms/Berth application 2027.pdf` | Fields, a list, check marks |
| 7 | Find it anywhere | Option-Cmd-F with `Documents` open in the side panel, "Kelda". From the home folder itself, AB+ leaves out Documents and others | Results in mail, PDF, slides, workbooks and the book |
| 8 | A repository | `Projects/tidewatch`, Shift-Cmd-G | Staged and changed files, history with merges, a stash, two worktrees. Commit, push, pull: it all works |
| 9 | Settle a conflict | `Projects/skerrow-atlas` | `styles/winter.yaml` with both colours; take one side and continue |
| 10 | A film | `Movies/The Long Way to Kelda/The Long Way to Kelda.mkv` | Chapters, subtitles in English and German, A for only the sea |
| 11 | Photos | `Pictures/2024-06 Lofoten`, then `DSC_0467 midnight sun.jpg` with Cmd-I | The grid, the panorama, the camera, the place on a map |
| 12 | Text in a picture | `Desktop/receipt.jpg`, Cmd-I, "Find Text" | €25.10 for lunch. Then crop it and draw an arrow |
| 13 | Turn it round | `Projects/models/Kelda Point lighthouse.glb`, then `Kelda relief.glb` | The light turns with Space, W shows the edges |
| 14 | Letters | `Documents/Studio/Brand/Ternhollow Sans/TernhollowSans[wght].ttf` | The slider from light to heavy. Type "İzmir, 60° north" |
| 15 | From notebook to slides | `Projects/tide-analysis/Storm of 5 December.ipynb`, `Documents/Studio/Reports/Storm of 5 December 2026.pdf`, `Documents/Studio/Talks/The Skerrow Isles Atlas.pptx` side by side | Tables, formulas and charts; an outline; notes for the speaker |
| 16 | Archives in archives | `Downloads/skerrow-elevation.zip` | `south.tar.gz` inside it, and a file of heights inside that |
| 17 | What has changed? | Compare the two folders in `Documents/Studio/Projects/Atlas/Styles`, then `Skerrow Isles, summer.png` with its October draft | New, missing and changed files. Two islands that nobody had drawn |
| 18 | Turn it into something else | `Documents/Studio/Finance/Budget 2027.xlsx`, Option-Cmd-S | A sheet as CSV, SQLite or PDF. Then `abp --convert webp --size 1600` for all photos |

## What still shows the real computer

`demo/open.sh` sets `ABP_DEMO`, which hides what comes from the computer: "Open in" has only the apps of macOS, Settings leaves out default apps
and file access, the side panel doesn't go above the demo folder, and "Paste" doesn't name files from elsewhere. These need care while recording:

- The panels for opening and saving files are macOS's own, with its sidebar, recent places and iCloud.
- "Show on a Map" and links open in the real browser.
- The menu bar, the Dock and notifications. Record only the window of AB+.

## Photos from an image model

The 13 pictures in `photos/`, such as the animals, the dunes and the desk, were generated with OpenAI's `gpt-image-2.6-flare`, from texts that
name no person and no real photographer. They show no people and no writing. `make.sh` only gives them a date, a camera and a place, so it needs
no key.

Each photo is one line of `PHOTOS` in `maker/photos.py`: with a scene that is computed, or with `None` and the name of a file in `photos/`. For
another picture put its file there and add a line, then run `demo/check.sh`.
