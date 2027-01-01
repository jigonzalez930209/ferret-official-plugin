# Ferret Official Plugins

Official native plugins for [Ferret](https://github.com/jigonzalez930209/ferret), distributed as prebuilt binaries per OS and architecture.

## Included Plugins

| Plugin | ID | Supported Formats |
| --- | --- | --- |
| Document Preview | `official-docs` | `.docx`, `.doc`, `.odt`, `.fodt`, `.rtf`, page by page, and PDFs of them and of Markdown |
| Diagrams | `official-diagram` | `.drawio`, `.excalidraw`, `.mmd` (Mermaid), `.dot` (Graphviz), `.xmind`, `.mm`, `.opml` (maps of ideas), saved as PNG, SVG or PDF |
| Routes and Maps | `official-geo` | `.gpx`, `.kml`, `.kmz`, `.geojson`, `.tcx`, `.fit`: the route, its heights and its pace, and one kind to another |
| Music and Sound | `official-audio` | `.mp3`, `.flac`, `.ogg`, `.opus`, `.m4a`, `.aac`, `.wav`, `.aiff`, `.lrc`: cover, tags to edit, lyrics, loudness and tones |
| SVG & Animated SVG | `official-svg` | `.svg`, `.svgz` (static & SMIL/CSS animated), also as PNG or PDF |
| Office & Spreadsheets | `official-office` | `.xlsx`, `.xlsm`, `.xls`, `.ods` as visual pages and sortable tables; `.pptx`, `.ppt`, `.odp` as rendered slides; also as PDF |
| PDF | `official-pdf` | `.pdf`: its pages, forms and signatures, and tools to merge, extract, split, turn, shrink, protect and make one from images |
| Text in Images | `official-ocr` | The text of images and scanned PDFs, read on the computer, also in Cyrillic, Chinese, Japanese, Korean and Arabic; PDFs that can be searched, and tables as Excel |
| Electronic Invoices | `official-bills` | `.xml`, `.xsig` and PDFs with one inside: Facturae, Peppol BIS 3.0, UBL, CII / Factur-X, CFDI, FatturaPA, KSeF, with offline check of the digital signature, also of the seal of a CFDI, and Excel tax summary |
| Calendars & Contacts | `official-pim` | `.ics`, `.ical`, `.vcs` calendars and `.vcf`, `.vcard` contacts, with export to Excel and CSV |
| QR & Barcodes | `official-qr` | Read QR, Aztec, Data Matrix and barcodes from images and PDFs offline, and generate PNG, SVG or Wi-Fi QR codes |
| CAD Plans | `official-cad` | `.dxf`, `.dwg`: the drawing and its sheets |
| Video and Audio | `official-media` | Make smaller, convert to MP4, cut, join, even out the volume, subtitles, take out or remove the sound, GIF, picture. Needs FFmpeg |
| Docker | `official-docker` | The services of a Compose project: state, start, stop, restart, logs, of all or of one, and what they use, with a card in My PC. Needs Docker or Podman |
| Origin of a Picture | `official-origin` | Content Credentials (C2PA) of pictures, videos, sounds and PDFs, and labels of AI generators, checked offline, one by one or a whole folder |
| Encrypt with a Password | `official-encrypt` | Files and folders, in the open [`age`](https://age-encryption.org) format, with a password or for the SSH or age key of somebody |
| Compare Files | `official-compare` | Two texts, documents, PDFs or sheets, line by line, and two pictures or the pages of two PDFs by how they look |
| Local AI Assistant | `official-assistant` | Summarize, ask about files or a folder, describe pictures, take data out to Excel, suggest names and folders, with a model on the computer: Ollama, LM Studio, llama.cpp |
| Nearby Devices | `official-nearby` | Files and folders, to and from a phone or a computer with [LocalSend](https://localsend.org), or any browser with a QR code |
| Subtitles and Transcription | `official-transcribe` | What is said in videos and recordings, as `.srt` or `.txt`, with who says each thing, and translated to English. Needs FFmpeg |
| 3D Models | `official-model` | `.stl`, `.step`, `.3mf`, `.obj`, `.glb`, `.gltf`, `.ply` |
| Markdown Preview | `official-markdown` | `.md`, `.markdown`, `.mdx` |
| HTML Preview | `official-html` | `.html`, `.htm`, `.xhtml`, with their pictures and tables; tables as CSV or Excel |
| Code Syntax Highlighting | `official-code` | Rust, Python, JS/TS, Go, C/C++, Java, Kotlin, C#, Ruby, PHP, Shell, TOML, YAML, JSON, CSS, SQL, Zig, Swift, and more; where JSON, TOML, YAML and XML are wrong; JSON and XML in order |
| CSV & Tables | `official-csv` | `.csv`, `.tsv`, `.jsonl`: every row, to sort, to search and to save as Excel or JSON, and what each column has |
| EPUB Books | `official-epub` | `.epub`, `.fb2` |
| SQLite Databases | `official-sqlite` | `.sqlite`, `.sqlite3`, `.db`: every row of each table, also as Excel or CSV, and SQL queries that only read |
| Jupyter Notebooks | `official-notebook` | `.ipynb` with its plots and tables, also as HTML, Markdown or code |
| Package Metadata | `official-package` | `.msi`, `.deb`, `.rpm`, `.appimage`, `.snap`, `.flatpak`, `.apk`, `.jar`, `.whl`, `.vsix`, `.nupkg`, `.crate`: name, version, permissions and files |
| Disk Images | `official-diskimg` | `.iso`, `.img`, `.vhd`, `.vhdx`, `.qcow2`, `.vmdk`: their partitions and files, to take them out without mounting; `.wim`: what it installs |
| Programs and Libraries | `official-binary` | `.exe`, `.dll`, `.sys`, `.so`, `.elf`, `.o`, `.a`, `.lib`, `.rlib`, `.wasm`: what they are, what they need and how they are protected |
| Private Data | `official-redact` | Finds emails, phones, accounts, cards, passwords and hidden details in photos, PDFs, Office and LibreOffice documents and texts, and saves a copy without them |
| Font Preview | `official-font` | `.ttf`, `.otf`, `.woff`, `.woff2`, with your text, their characters and their styles |
| Torrent Info | `official-torrent` | `.torrent`: what it brings, its magnet link, and whether what was downloaded is whole |
| Comic Books | `official-comic` | `.cbz`, `.cbr`, `.cb7` |
| Microscope Images | `official-micro` | `.tif`, `.tiff` of 8 to 64 bits, stacks and channels (OME-TIFF, ImageJ), `.lsm`, `.czi`, `.fits` of astronomy, and Bruker and Veeco atomic force scans (`.spm`, `.000` to `.999`) |
| Textures and Sprites | `official-texture` | `.dds`, `.ktx2`, `.tga`, `.hdr`, `.exr` and `.aseprite` with its layers and animation, also as PNG |
| Design Files and Palettes | `official-design` | `.ai`, `.eps`, `.sketch`, `.fig` and `.indd` by what they carry inside, and `.ase` and `.aco` palettes |
| Camera RAW | `official-raw` | `.cr2`, `.cr3`, `.nef`, `.arw`, `.dng`, `.orf`, `.rw2`, `.raf`: the picture of the camera, or the photo developed from the sensor, how it was taken and its histogram; saved as JPEG |
| Parquet, Arrow & Avro | `official-parquet` | `.parquet`, `.arrow`, `.feather`, `.avro`: rows and columns, what each one has, also as Excel, CSV or JSON |
| Layered Images | `official-psd` | `.psd`, `.psb`, `.xcf`, `.kra`, `.ora` and their layers, also as PNG |
| Certificates | `official-cert` | `.pem`, `.crt`, `.cer`, `.der`, `.csr`, `.crl`, `.p12`, `.pfx`, and the public keys of SSH (`.pub`) and OpenPGP (`.asc`, `.gpg`, `.pgp`). Private keys are never shown |
| Git | `official-git` | Branches as a graph, the state of each file, commit, pull, push, branches, merges and their conflicts, stash, history, changes and blame. See [below](#git) |

Install directly from Ferret via **Settings -> Plugins -> Official Plugins -> Refresh catalog**.

## Git

With Ferret 0.24 or newer (an older one only shows a preview with the branch, the state
and the last commits):

- **Graph**: every branch keeps its lane and color, as in
  [Git Herder](https://github.com/jigonzalez930209/git-herder). Click a commit to see its
  files; right-click for its actions; double-click a branch to switch to it.
- **Folders**: each file shows its state (`M` modified, `A` added, `U` untracked, `!`
  conflict), and a folder with changes inside has a dot.
- **Actions**: stage, unstage, commit, fetch, pull, push, new branch or tag, switch, merge,
  cherry-pick, revert, put changes aside and back, abort, clone and create.
- **Nothing is lost**: there is no reset or force push, and only merged branches can be
  deleted.
- **Repositories are not trusted**: looking at one never runs the programs its config or
  its hooks name. Before changing it, the plugin lists them and asks. The answer is
  forgotten when the plugin is updated.

It needs Git 2.31 or newer. It never asks for a password: use an SSH agent or a credential
helper.

## Third-party parts

`official-ocr` includes two models of [PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)
(PP-OCRv5 mobile detection and Latin recognition), under the Apache License 2.0. Where they
come from is in [`models/README.md`](crates/ferret-plugin-ocr/models/README.md).

`official-docs`, `official-office` and `official-cad` draw with the engines of
[ArtCraft](https://github.com/storytold/artcraft): WordCraft, DeckCraft, GridCraft and CADCraft.

`official-origin` includes the trust lists of the C2PA Conformance Program, under CC BY 4.0.
Where they come from is in [`trust/README.md`](crates/ferret-plugin-origin/trust/README.md).

What comes next is in the [roadmap](ROADMAP.md).

## Development

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

To try every plugin inside Ferret, run `scripts/test-official-plugins.sh` from a
[Ferret](https://github.com/jigonzalez930209/ferret) checkout next to this one.

### End to end

`e2e/` tries the plugins as people get them: packed as in a release, opened by the code of
Ferret and in its sandbox. Each format is previewed and each action is run, and what it makes
is checked. A plugin with a format or an action that nobody tries fails.

```sh
cargo build --release --workspace
e2e/local.sh                    # all of them, with the Ferret next to this checkout
e2e/local.sh official-pdf       # only one
```

On GitHub, [`e2e.yml`](.github/workflows/e2e.yml) does it on clean machines with Ubuntu 22.04,
24.04 and 26.04 and Windows Server 2025, and also inside the window of Ferret. A
release publishes the same packages that were tried, and only if everything passes.

### Versions

Each plugin has its own version, that of the release in which it last changed. Only those
that change are built and tried; the others go into the next release as they are, the same
files. To change a plugin:

1. Put the version of the next release in the `Cargo.toml` of the workspace.
2. Put it too in every `plugin*.toml` of the plugin. The CI says so if you forget.

A change in `ferret-plugin-sdk` or in a dependency does not ask for new versions: the tests of
every plugin that uses it run, and you raise the version of those that need it, all of them
if it is a security repair. `scripts/plugins.py plan e2e` says what would be built.

When `e2e/` changes, and each week, the published packages are tried again without building
them.

For a new format, add `e2e/fixtures/sample.<ext>`; for a new action, its case in
`e2e/src/actions.rs`.

A plugin is a crate with a `plugin.toml` in `crates/`; the release workflow finds
it there.
