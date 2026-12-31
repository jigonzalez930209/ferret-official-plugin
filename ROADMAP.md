# Roadmap of the official plugins (`v0.14.0` – `v0.20.0`)

What was done up to `v0.13.0` is in the [roadmap of Ferret](https://github.com/jigonzalez930209/ferret/blob/main/ROADMAP.md).
The reasons for this one are in [what users value](https://github.com/jigonzalez930209/ferret/blob/main/docs/project/users.md).

## What decides it

- **What is most used goes first.** By downloads: Markdown (93), documents (89), PDF (88), Office (86), code (85),
  SVG (84) and Git (77). They are few and count our own checks: they give an order, not a size.
- **What is asked for elsewhere and is missing here**: `.ai` and `.eps`, `.dds` and `.tga` (PowerToys: 77 and 30
  votes), `.mobi`, `.xmind`, `.aseprite`, `.fits` (plugins of QuickLook, 22 to 81 stars).
- **Few new plugins.** Four in seven versions. A format goes into the plugin that is nearest to it.

## Rules

- They work without internet, never change the file they show, and never run what is inside of it.
- Each format and each action has its case in `e2e/`, on every system where it is published.
- A format of others is only read with an open library or a public description. If it can only be half read, the
  plugin says what is missing.
- No emails.

| Version | Theme | Needs |
|---|---|---|
| `v0.14.0` | The seven most used, polished | Ferret `v0.43.0` |
| `v0.15.0` | ARM64, languages and smaller | Ferret `v0.44.0` |
| `v0.16.0` | Git and Docker | Ferret `v0.50.0` |
| `v0.17.0` | Design, games and maps of ideas | Ferret `v0.51.0` |
| `v0.18.0` | Columns, search and places | Ferret `v0.52.0` |
| `v0.19.0` | Books, plans and certification | Ferret `v0.53.0` |
| `v0.20.0` | **macOS** | Ferret `v0.55.0` |

## `v0.14.0` — The seven most used, polished
- [x] **First page in under 300 ms** for `official-pdf`, `-docs`, `-office`, `-markdown`, `-code` and `-svg`, with usual files, and a check in CI that says when it gets worse. *Checked by `e2e/`, best of three; code and Markdown also with a file of thousands of lines.*
- [ ] **A set of real files** with free licences (long, with errors, with a password, in other alphabets): each opens or says why not. What is seen is compared with a picture.
- [ ] `official-markdown`: formulas, links between files and the diagrams of `official-diagram`. *Formulas and diagrams are done. Links between files are missing: Ferret opens every link as a web address, so it needs a change there.*
- [x] `official-code`: more languages, plain text with any extension, and very big logs with their levels in color. Also `.rst`, `.adoc`, `.org`, `.tex`, `.plist`. *Plain text of any other extension is already shown by Ferret itself.*
- [x] `official-pdf`: comments and marks, seen and added in a copy.
- [x] `official-office`: formulas shown, comments, and the notes of the slides of PowerPoint too (those of `.odp` are already read).
- [x] `official-git`: what Git Herder does and is still missing here: compare branches and history of a folder.

## `v0.15.0` — ARM64, languages and smaller
- [ ] Every plugin for **ARM64** on Windows and Linux, tried on machines of that kind.
- [ ] Their texts in the new languages of Ferret `v0.44.0`.
- [ ] **Smaller downloads**: measure each one, take out what is repeated, and say the size in the catalog before installing.
- [ ] **Offer the plugin when it is needed**: the catalog says which formats each one opens, so that Ferret can offer it on a file that it cannot show.

## `v0.16.0` — Git and Docker, with Ferret `v0.50.0`
- [x] `official-git`: the history in groups by day that can be read at a glance, and its actions while inside a repository, not only with it selected.
- [x] `official-docker`: an error of connection says why (not installed, service stopped, no permission) and what to do.

## `v0.17.0` — Design, games and maps of ideas
- [ ] New **`official-design`**: `.ai` and `.eps` when they have a PDF or a picture inside, `.sketch`, `.fig` and `.indd` by the picture they carry, palettes `.ase` and `.aco`. It says when what is seen is only that picture.
- [ ] New **`official-texture`**: `.dds`, `.tga`, `.ktx2`, `.hdr`, `.exr`, `.aseprite` with its layers and its animation; saved as PNG.
- [ ] `official-diagram`: `.xmind`, `.mm` (FreeMind) and `.opml`.
- [ ] `official-micro`: `.fits`, of astronomy.

## `v0.18.0` — Columns, search and places
*What Ferret already shows of these is to be ticked before starting.*

The plugins already know these things; now they can be seen without opening each file.
- [ ] **Columns**: camera and lens (`raw`), artist, album and length (`audio`), pages and author (`pdf`, `docs`), size (`cad`, `model`), total and date (`bills`), state and last change (`git`), expiry (`cert`).
- [ ] **Small pictures in the grid**: PDF, Office, 3D, plans, PSD, RAW, books, comics, fonts and design.
- [ ] **Text for the search**: PDF, documents, Office, books, notebooks and, if the user turns it on, what `ocr` reads.
- [ ] **Convert to…**: one single menu with what `media`, `docs`, `office`, `svg`, `raw`, `model`, `csv` and `parquet` already do.
- [ ] Everything can be turned off, plugin by plugin, and none slows down a folder of 10,000 files.
- [ ] New **`official-storage`**: S3 and those that work like it (MinIO, R2, B2), browsed as a folder. Keys are kept in the safe of the system.
- [ ] Study Google Drive, OneDrive and Dropbox: they ask for a registered application, and Google for a review. Written with its cost before promising it.
- [ ] `official-docker`: files of a container and of a volume, as a folder.
- [ ] `official-diskimg`: a disk image browsed as a folder.
- [ ] `official-nearby`: also through the places, to drop files on a device.

## `v0.19.0` — Books, plans and certification
- [ ] `official-epub`: `.mobi` and `.azw3` without protection; the page where you were.
- [ ] `official-model`: `.gcode` with its layers and time, `.usdz`, and `.ifc` of buildings.
- [ ] New **`official-logs`**: `.evtx` of Windows, `journal` of Linux and `.har`, with filters. Only if `v0.14.0` shows that `official-code` is not enough.
- [ ] **All certified** with Ferret `v0.53.0`: speed, memory, damaged files, no internet, and permissions, each on its own.
- [ ] **What depends on the system** in each plugin written down: FFmpeg, Docker, Git, fonts, models. It is the list of work of `v0.20.0`.

## `v0.20.0` — macOS
- [ ] `macos-15` and `macos-26` in the checks and in `e2e/`, with Apple silicon; Intel while there are machines for it.
- [ ] **Three waves**, each published in the beta of Ferret `v0.55.0`:
  1. Those that only read: PDF, documents, Office, Markdown, code, SVG, data, books, pictures, plans and 3D.
  2. Those that use other programs or the network: Git, media, Docker, nearby, storage.
  3. Those with models: OCR, transcription and assistant, with the graphics of the Mac if it helps.
- [ ] **Signed**, as Ferret: macOS does not start on Apple silicon a program without any signature. To be seen what is asked of a program that Ferret downloads.
- [ ] **The sandbox of Ferret for macOS**: each plugin works with the permissions it asks for and no more.
- [ ] Formats of the Mac: `.pages`, `.numbers` and `.key` by the picture they carry, `.webarchive`, and `.dmg` and `.pkg` in `official-diskimg` and `official-package`.

*Done when*: every plugin passes on macOS the same cases as on Linux and Windows. The one that does not is not published for macOS, and the catalog says so.

## Left out

| What | Why |
|---|---|
| Emails (`.eml`, `.msg`) | Decided by the owner of the project |
| Programs that open or edit instead of showing | Ferret opens each file with its program |
| Formats with protection (DRM) | They are not to be broken |
| Anything that needs an account of ours or a server | There is none |
