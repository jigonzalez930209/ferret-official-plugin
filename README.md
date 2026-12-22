# Ferret Official Plugins

Official native preview plugins for [Ferret](https://github.com/jigonzalez930209/ferret), distributed as prebuilt binaries per OS and architecture.

## Included Plugins

| Plugin | ID | Supported Formats |
| --- | --- | --- |
| Document Preview | `official-docs` | `.docx`, `.doc`, `.odt`, `.fodt`, `.rtf` |
| SVG & Animated SVG | `official-svg` | `.svg`, `.svgz` (static & SMIL/CSS animated) |
| Office & Spreadsheets | `official-office` | `.xlsx`, `.xlsm`, `.xls`, `.ods`, `.pptx`, `.ppt`, `.odp` |
| PDF Preview | `official-pdf` | `.pdf` (multi-page rasterized) |
| Markdown Preview | `official-markdown` | `.md`, `.markdown`, `.mdx` |
| HTML Preview | `official-html` | `.html`, `.htm`, `.xhtml` |
| Code Syntax Highlighting | `official-code` | Rust, Python, JS/TS, Go, C/C++, Java, Kotlin, C#, Ruby, PHP, Shell, TOML, YAML, JSON, CSS, SQL, Zig, Swift, and more |
| CSV & Tables | `official-csv` | `.csv`, `.tsv`, `.jsonl` (separator and encoding detected) |
| EPUB Books | `official-epub` | `.epub` |
| SQLite Databases | `official-sqlite` | `.sqlite`, `.sqlite3`, `.db` |
| Jupyter Notebooks | `official-notebook` | `.ipynb` |
| Package Metadata | `official-package` | `.apk`, `.jar`, `.deb`, `.rpm`, `.whl`, `.vsix` (name, version, files) |
| Font Preview | `official-font` | `.ttf`, `.otf`, `.woff`, `.woff2` |
| Torrent Info | `official-torrent` | `.torrent` |
| Comic Books | `official-comic` | `.cbz`, `.cbr` |
| Camera RAW | `official-raw` | `.cr2`, `.cr3`, `.nef`, `.arw`, `.dng`, `.orf`, `.rw2`, `.raf` (embedded JPEG) |
| Parquet Data | `official-parquet` | `.parquet` (schema and first rows) |
| Layered Images | `official-psd` | `.psd`, `.psb`, `.xcf`, `.kra`, `.ora` |
| Certificates | `official-cert` | `.pem`, `.crt`, `.cer`, `.der` (private keys are never shown) |
| Git | `official-git` | Branches as a graph, the state of each file, commit, pull, push, branches, merges, stash, history, changes and blame. See [below](#git) |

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

## Development

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

To try every plugin inside Ferret, run `scripts/test-official-plugins.sh` from a
[Ferret](https://github.com/jigonzalez930209/ferret) checkout next to this one.

A plugin is a crate with a `plugin.toml` in `crates/`; the release workflow packages all
of them and writes the tag's version in their manifests.
