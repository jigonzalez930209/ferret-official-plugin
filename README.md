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
| Git Viewer | `official-git` | Git repository folders (never runs programs named in the repository's config) |

Install directly from Ferret via **Settings -> Plugins -> Official Plugins -> Refresh catalog**.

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
