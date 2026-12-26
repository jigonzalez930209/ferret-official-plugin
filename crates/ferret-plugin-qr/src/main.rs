#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Official Ferret plugin for offline QR, Aztec, Data Matrix and 1D barcode reading & QR generation.

mod payload;

use std::fs::File;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use craft_pdf::interpret::InterpreterSettings;
use craft_pdf::raster::{Options as RasterOptions, RenderCache, render as render_pdf_page};
use ferret_plugin_sdk::{
    Params, PreviewBlock, Response, free_name, read_limited, run_plugin, save_new, tr, trn,
};
use flate2::read::GzDecoder;
use image::imageops::FilterType;
use image::{DynamicImage, GrayImage, ImageFormat, Luma, RgbaImage};
use qrcode::render::svg;
use qrcode::{Color as QrColor, EcLevel, QrCode};
use rxing::common::HybridBinarizer;
use rxing::multi::{GenericMultipleBarcodeReader, MultipleBarcodeReader};
use rxing::{
    BarcodeFormat, BinaryBitmap, DecodeHints, Luma8LuminanceSource, MultiFormatReader,
    MultiUseMultiFormatReader, Reader,
};

const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_PDF_PAGES: usize = 15;
const PDF_SCAN_WIDTH: f32 = 1600.0;
const SVG_SCAN_SIDE: f32 = 1200.0;
const QR_PNG_TARGET_PX: u32 = 1024;
const QUIET_MODULES: u32 = 4;
const MAX_SCAN_SIDE: u32 = 1800;

#[derive(Clone, Debug, PartialEq, Eq)]
struct FoundCode {
    source: String,
    format: String,
    text: String,
}

fn main() {
    run_plugin(&["action/run"], |_, params| match params.action.as_str() {
        "read" => read_codes(&params.paths, &params.ferret.language),
        "make" => make_from_input(params, false),
        "make-svg" => make_from_input(params, true),
        "make-wifi" => make_wifi_from_form(params),
        other => Err(format!("Unknown action: {other}")),
    });
}

fn read_codes(paths: &[PathBuf], lang: &str) -> Result<Response, String> {
    if paths.is_empty() {
        return Err(tr(lang, "No files selected", "No se seleccionó ningún archivo").into());
    }
    let mut found = Vec::new();
    let mut first_err = None;
    let mut notes = Vec::new();
    for path in paths {
        match scan_file(path, paths.len() > 1, lang) {
            Ok((codes, note)) => {
                found.extend(codes);
                notes.extend(note);
            }
            Err(e) => {
                notes.push(e.clone());
                first_err.get_or_insert(e);
            }
        }
    }
    let notes = notes.into_iter().map(PreviewBlock::note);

    if found.is_empty() {
        if paths.len() == 1
            && let Some(err) = first_err
        {
            return Err(err);
        }
        let none = PreviewBlock::note(tr(
            lang,
            "No QR codes or barcodes were found.",
            "No se encontraron códigos QR ni códigos de barras.",
        ));
        return Ok(Response {
            blocks: std::iter::once(none).chain(notes).collect(),
            ..Default::default()
        });
    }

    let mut blocks = vec![PreviewBlock::heading(
        1,
        trn(
            lang,
            found.len(),
            ("code found", "codes found"),
            ("código encontrado", "códigos encontrados"),
        ),
    )];
    for (idx, code) in found.iter().enumerate() {
        if idx > 0 {
            blocks.push(PreviewBlock::Rule);
        }
        if !code.source.is_empty() {
            blocks.push(PreviewBlock::heading(2, &code.source));
        }
        blocks.extend(payload::describe_payload(&code.format, &code.text, lang));
    }
    blocks.extend(notes);

    Ok(Response {
        blocks,
        ..Default::default()
    })
}

/// The codes of a file, and what has to be told of it.
type Scanned = (Vec<FoundCode>, Option<String>);

fn scan_file(path: &Path, include_name: bool, lang: &str) -> Result<Scanned, String> {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let bytes = read_limited(file, MAX_FILE_BYTES, &name)?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    match ext.as_str() {
        "pdf" => scan_pdf(&bytes, &name, include_name, lang),
        "svg" | "svgz" => {
            let gray = rasterize_svg_to_gray(&bytes)?;
            let prefix = if include_name { name } else { String::new() };
            Ok((scan_gray(&gray, &prefix), None))
        }
        _ => {
            let img = image::load_from_memory(&bytes).map_err(|e| format!("{name}: {e}"))?;
            let gray = on_white(img);
            let prefix = if include_name { name } else { String::new() };
            Ok((scan_gray(&gray, &prefix), None))
        }
    }
}

fn scan_pdf(bytes: &[u8], name: &str, include_name: bool, lang: &str) -> Result<Scanned, String> {
    let pdf =
        craft_pdf::open(Arc::new(bytes.to_vec()), None).map_err(|e| format!("{name}: {e}"))?;
    let pages = pdf.pages();
    let count = pages.len().min(MAX_PDF_PAGES);
    let settings = InterpreterSettings::default();
    let mut all = Vec::new();
    for (i, page) in pages.iter().take(count).enumerate() {
        let cache = RenderCache::new();
        let (w, _) = page.render_dimensions();
        let scale = (PDF_SCAN_WIDTH / w.max(1.0)).clamp(1.0, 3.0);
        let opts = RasterOptions {
            scale: [scale, scale],
            background: [255, 255, 255, 255],
            ..RasterOptions::default()
        };
        let Ok(raster) = render_pdf_page(page, &cache, &settings, &opts) else {
            continue;
        };
        let Some(rgba) = RgbaImage::from_raw(raster.width, raster.height, raster.bytes().to_vec())
        else {
            continue;
        };
        let gray = DynamicImage::ImageRgba8(rgba).into_luma8();
        let page_label = format!("{} {}", tr(lang, "Page", "Página"), i + 1);
        let source = if include_name {
            format!("{name} · {page_label}")
        } else if pages.len() > 1 {
            page_label
        } else {
            String::new()
        };
        all.extend(scan_gray(&gray, &source));
    }
    let note = (pages.len() > count).then(|| match lang {
        "es" => format!(
            "{name}: solo se han leído las {count} primeras páginas de {}.",
            pages.len()
        ),
        _ => format!(
            "{name}: only the first {count} pages of {} were read.",
            pages.len()
        ),
    });
    Ok((all, note))
}

/// In grey, with what is transparent in white: many codes are black on nothing.
fn on_white(img: DynamicImage) -> GrayImage {
    if !img.color().has_alpha() {
        return img.into_luma8();
    }
    let img = img.into_luma_alpha8();
    GrayImage::from_fn(img.width(), img.height(), |x, y| {
        let [luma, alpha] = img.get_pixel(x, y).0;
        let (luma, alpha) = (u32::from(luma), u32::from(alpha));
        Luma([((luma * alpha + 255 * (255 - alpha)) / 255) as u8])
    })
}

fn rasterize_svg_to_gray(bytes: &[u8]) -> Result<GrayImage, String> {
    let xml = if bytes.starts_with(&[0x1f, 0x8b]) {
        let mut dec = GzDecoder::new(bytes);
        let mut s = String::new();
        dec.read_to_string(&mut s)
            .map_err(|e| format!("SVGZ decompress error: {e}"))?;
        s
    } else {
        String::from_utf8(bytes.to_vec()).map_err(|e| format!("Invalid SVG UTF-8: {e}"))?
    };
    let opts = usvg::Options::default();
    let fonts = usvg::FontdbResolver::system();
    let resolvers = usvg::Resolvers {
        font: &fonts,
        ..usvg::Resolvers::default()
    };
    let tree =
        usvg::Tree::from_str(&xml, &opts, &resolvers).map_err(|e| format!("Invalid SVG: {e}"))?;
    let size = tree.size();
    let w = size.width().max(1.0);
    let h = size.height().max(1.0);
    let scale = (SVG_SCAN_SIDE / w.max(h)).clamp(0.5, 8.0);
    let pw = (w * scale).round().clamp(32.0, 2400.0) as u32;
    let ph = (h * scale).round().clamp(32.0, 2400.0) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(pw, ph).ok_or("Cannot allocate SVG pixmap")?;
    pixmap.fill(tiny_skia::Color::WHITE);
    resvg::render(
        &tree,
        usvg::Transform::from_scale(pw as f32 / w, ph as f32 / h),
        &mut pixmap.as_mut(),
    );
    let rgba = RgbaImage::from_raw(pw, ph, pixmap.take()).ok_or("Cannot convert SVG pixmap")?;
    Ok(DynamicImage::ImageRgba8(rgba).into_luma8())
}

/// The codes of a picture. A big photo is read at a smaller size, which is enough for nearly
/// all; if there is nothing, a quick look at all its pixels finds the small QR codes.
fn scan_gray(gray: &GrayImage, source: &str) -> Vec<FoundCode> {
    let (w, h) = gray.dimensions();
    let longest = w.max(h);
    if longest <= MAX_SCAN_SIDE {
        return scan_all(gray, source, true);
    }
    let fit = |side: u32| (side * MAX_SCAN_SIDE / longest).max(1);
    let small = image::imageops::resize(gray, fit(w), fit(h), FilterType::Triangle);
    let mut found = scan_all(&small, source, true);
    if found.is_empty() {
        scan_qr(gray, source, &mut found);
    }
    found
}

fn push_unique(found: &mut Vec<FoundCode>, source: &str, fmt: String, text: String) {
    if !text.is_empty() && !found.iter().any(|c| c.text == text) {
        found.push(FoundCode {
            source: source.to_owned(),
            format: fmt,
            text,
        });
    }
}

fn scan_all(gray: &GrayImage, source: &str, again: bool) -> Vec<FoundCode> {
    let (w, h) = gray.dimensions();
    if w < 8 || h < 8 {
        return Vec::new();
    }
    let raw = gray.as_raw();
    let mut found: Vec<FoundCode> = Vec::new();

    // 1. Multi-barcode ZXing pass (QR, Aztec, DataMatrix, PDF417, EAN, UPC, Code 128/39, ITF...).
    let hints = DecodeHints {
        TryHarder: Some(true),
        AlsoInverted: Some(true),
        ..DecodeHints::default()
    };
    let multi_reader = MultiUseMultiFormatReader::default();
    let mut multi_scanner = GenericMultipleBarcodeReader::new(multi_reader);
    if let Ok(src) = Luma8LuminanceSource::new(raw.clone(), w, h) {
        let mut bitmap = BinaryBitmap::new(HybridBinarizer::new(src));
        if let Ok(results) = multi_scanner.decode_multiple_with_hints(&mut bitmap, &hints) {
            for r in results {
                push_unique(
                    &mut found,
                    source,
                    pretty_barcode_format(*r.getBarcodeFormat()),
                    r.getText().to_owned(),
                );
            }
        }
    }

    // 2. Single-barcode ZXing pass (sometimes catches full-bleed 1D/2D symbols that multi-split misses).
    if found.is_empty()
        && let Ok(src) = Luma8LuminanceSource::new(raw.clone(), w, h)
    {
        let mut single = MultiFormatReader::default();
        let mut bmp2 = BinaryBitmap::new(HybridBinarizer::new(src));
        if let Ok(r) = single.decode_with_hints(&mut bmp2, &hints) {
            push_unique(
                &mut found,
                source,
                pretty_barcode_format(*r.getBarcodeFormat()),
                r.getText().to_owned(),
            );
        }
    }

    scan_qr(gray, source, &mut found);

    // The bars of a product can be "seen" in the texture of a photo: they are only believed
    // when they are read again at another size.
    if again && found.iter().any(is_bars) {
        let side = |n: u32| (n * 4 / 5).max(8);
        let smaller = image::imageops::resize(gray, side(w), side(h), FilterType::Triangle);
        let second = scan_all(&smaller, source, false);
        found.retain(|c| !is_bars(c) || second.iter().any(|o| o.text == c.text));
    }
    found
}

/// Whether it is a code of bars, which has little to tell a mistake.
fn is_bars(code: &FoundCode) -> bool {
    let square = ["QR Code", "Aztec", "Data Matrix", "PDF417", "MaxiCode"];
    !square.contains(&code.format.as_str())
}

/// Another reader of QR codes, quicker and better with those seen from a side.
fn scan_qr(gray: &GrayImage, source: &str, found: &mut Vec<FoundCode>) {
    let (w, h) = (gray.width() as usize, gray.height() as usize);
    let raw = gray.as_raw();
    let mut prep = rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| raw[y * w + x]);
    for grid in prep.detect_grids() {
        if let Ok((_, content)) = grid.decode() {
            push_unique(found, source, "QR Code".into(), content);
        }
    }
}

fn pretty_barcode_format(fmt: BarcodeFormat) -> String {
    match fmt {
        BarcodeFormat::QR_CODE | BarcodeFormat::MICRO_QR_CODE => "QR Code".into(),
        BarcodeFormat::AZTEC => "Aztec".into(),
        BarcodeFormat::DATA_MATRIX => "Data Matrix".into(),
        BarcodeFormat::PDF_417 => "PDF417".into(),
        BarcodeFormat::MAXICODE => "MaxiCode".into(),
        BarcodeFormat::EAN_13 => "EAN-13".into(),
        BarcodeFormat::EAN_8 => "EAN-8".into(),
        BarcodeFormat::UPC_A => "UPC-A".into(),
        BarcodeFormat::UPC_E => "UPC-E".into(),
        BarcodeFormat::CODE_128 => "Code 128".into(),
        BarcodeFormat::CODE_39 => "Code 39".into(),
        BarcodeFormat::CODE_93 => "Code 93".into(),
        BarcodeFormat::ITF => "ITF".into(),
        BarcodeFormat::CODABAR => "Codabar".into(),
        other => format!("{other:?}"),
    }
}

fn target_folder(paths: &[PathBuf]) -> Result<PathBuf, String> {
    let first = paths.first().ok_or("No folder selected")?;
    if first.is_dir() {
        Ok(first.clone())
    } else {
        first
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| "Cannot determine target folder".into())
    }
}

fn make_from_input(params: &Params, as_svg: bool) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    let folder = target_folder(&params.paths)?;
    let content = params
        .input
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            tr(
                lang,
                "Enter the text or URL for the QR code",
                "Escribe el texto o enlace para el código QR",
            )
            .to_owned()
        })?;
    write_qr_file(&folder, "QR", content, EcLevel::M, as_svg, lang)
}

fn make_wifi_from_form(params: &Params) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    let folder = target_folder(&params.paths)?;
    let str_field = |key: &str| -> String {
        params
            .form
            .get(key)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned()
    };
    let ssid = str_field("ssid");
    if ssid.trim().is_empty() {
        return Err(tr(
            lang,
            "Wi-Fi network name (SSID) is required",
            "Falta el nombre de la red Wi-Fi (SSID)",
        )
        .into());
    }
    let password = str_field("password");
    let security = {
        let s = str_field("security");
        if s.is_empty() { "WPA".into() } else { s }
    };
    let hidden = params
        .form
        .get("hidden")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let as_svg = str_field("format") == "svg";

    let content = payload::encode_wifi(ssid.trim(), &password, &security, hidden);
    let safe_stem: String = ssid
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' ') {
                c
            } else {
                '-'
            }
        })
        .take(40)
        .collect();
    let stem = if safe_stem.trim().is_empty() {
        "WiFi-QR".to_owned()
    } else {
        format!("WiFi-{}", safe_stem.trim())
    };
    write_qr_file(&folder, &stem, &content, EcLevel::H, as_svg, lang)
}

fn write_qr_file(
    folder: &Path,
    stem: &str,
    content: &str,
    ecc: EcLevel,
    as_svg: bool,
    lang: &str,
) -> Result<Response, String> {
    let code = QrCode::with_error_correction_level(content.as_bytes(), ecc)
        .or_else(|_| QrCode::with_error_correction_level(content.as_bytes(), EcLevel::L))
        .map_err(|e| format!("QR data is too long: {e}"))?;

    let ext = if as_svg { "svg" } else { "png" };
    let bytes = if as_svg {
        let svg_str = code
            .render::<svg::Color<'_>>()
            .min_dimensions(512, 512)
            .quiet_zone(true)
            .build();
        svg_str.into_bytes()
    } else {
        encode_qr_png(&code)?
    };

    let out_path = free_name(&folder.join(format!("{stem}.{ext}")));
    save_new(&out_path, &bytes)?;
    let out_name = out_path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    Ok(Response {
        message: Some(format!(
            "{} {out_name}",
            tr(lang, "Saved QR code in", "Código QR guardado en")
        )),
        refresh: true,
        ..Default::default()
    })
}

fn encode_qr_png(code: &QrCode) -> Result<Vec<u8>, String> {
    let modules = code.width() as u32;
    let total_modules = modules + QUIET_MODULES * 2;
    let scale = (QR_PNG_TARGET_PX / total_modules.max(1)).clamp(6, 32);
    let side = total_modules * scale;

    let mut img = GrayImage::from_pixel(side, side, Luma([255u8]));
    let colors = code.to_colors();
    for my in 0..modules {
        for mx in 0..modules {
            if colors[(my * modules + mx) as usize] == QrColor::Dark {
                let px0 = (mx + QUIET_MODULES) * scale;
                let py0 = (my + QUIET_MODULES) * scale;
                for dy in 0..scale {
                    for dx in 0..scale {
                        img.put_pixel(px0 + dx, py0 + dy, Luma([0u8]));
                    }
                }
            }
        }
    }

    let mut buf = Vec::new();
    DynamicImage::ImageLuma8(img)
        .write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)
        .map_err(|e| format!("PNG encode error: {e}"))?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferret_plugin_sdk::Host;

    /// The bars of an EAN-13, with modules of 4 pixels.
    fn ean13(digits: &str) -> GrayImage {
        const LEFT: [&str; 10] = [
            "0001101", "0011001", "0010011", "0111101", "0100011", "0110001", "0101111", "0111011",
            "0110111", "0001011",
        ];
        const ODD: [&str; 10] = [
            "LLLLLL", "LLGLGG", "LLGGLG", "LLGGGL", "LGLLGG", "LGGLLG", "LGGGLL", "LGLGLG",
            "LGLGGL", "LGGLGL",
        ];
        let d: Vec<usize> = digits.bytes().map(|b| usize::from(b - b'0')).collect();
        let flip = |s: &str| -> String {
            let other = |c| if c == '0' { '1' } else { '0' };
            s.chars().map(other).collect()
        };
        let mut bars = "0".repeat(12) + "101";
        for (i, kind) in ODD[d[0]].chars().enumerate() {
            let code = LEFT[d[i + 1]];
            if kind == 'L' {
                bars.push_str(code);
            } else {
                bars.extend(flip(code).chars().rev());
            }
        }
        bars.push_str("01010");
        for digit in &d[7..] {
            bars.push_str(&flip(LEFT[*digit]));
        }
        bars.push_str("101");
        bars.push_str(&"0".repeat(12));
        let bars = bars.into_bytes();
        GrayImage::from_fn(bars.len() as u32 * 4, 200, |x, _| {
            Luma([if bars[x as usize / 4] == b'1' { 0 } else { 255 }])
        })
    }

    #[test]
    fn bars_are_read_and_not_made_up() {
        let found = scan_gray(&ean13("9788437604947"), "");
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].text, "9788437604947");

        // Soft stains, like the background of a photo.
        let mut seed = 7u32;
        for _ in 0..6 {
            let tiny = GrayImage::from_fn(60, 45, |_, _| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                Luma([(seed >> 24) as u8])
            });
            let photo = image::imageops::resize(&tiny, 1200, 900, FilterType::CatmullRom);
            assert_eq!(scan_gray(&photo, ""), Vec::new());
        }
    }

    #[test]
    fn a_small_code_is_found_in_a_big_photo() {
        let code = QrCode::new(b"https://ferret.example/kiwi").unwrap();
        let png = encode_qr_png(&code).unwrap();
        let code = image::load_from_memory(&png).unwrap().into_luma8();
        let code = image::imageops::resize(&code, 150, 150, FilterType::Triangle);
        let mut photo = GrayImage::from_pixel(4000, 3000, Luma([170]));
        image::imageops::overlay(&mut photo, &code, 2100, 1700);
        let found = scan_gray(&photo, "");
        assert!(found.iter().any(|c| c.text.contains("kiwi")), "{found:?}");
    }

    #[test]
    fn round_trips_png_svg_and_wifi_qr_codes() {
        let dir = tempfile::tempdir().unwrap();

        // 1. Generate PNG QR code and read it back offline.
        let mut params = Params {
            action: "make".into(),
            paths: vec![dir.path().to_path_buf()],
            input: Some("https://jigonzalez930209.github.io/ferret/?q=kiwi".into()),
            ferret: Host {
                language: "en".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let made_png = make_from_input(&params, false).unwrap();
        assert!(made_png.refresh);
        let png_path = dir.path().join("QR.png");
        assert!(png_path.is_file());

        // 2. Generate SVG QR code and read it back offline.
        params.input = Some("mailto:kiwi@ferret.example".into());
        make_from_input(&params, true).unwrap();
        let svg_path = dir.path().join("QR.svg");
        assert!(svg_path.is_file());

        // 3. Generate Wi-Fi QR code via API 4 typed form and read all three at once!
        let mut form = std::collections::BTreeMap::new();
        form.insert("ssid".into(), serde_json::json!("Casa Kiwi"));
        form.insert("password".into(), serde_json::json!("secreto;123"));
        form.insert("security".into(), serde_json::json!("WPA"));
        form.insert("hidden".into(), serde_json::json!(true));
        form.insert("format".into(), serde_json::json!("png"));
        let wifi_params = Params {
            action: "make-wifi".into(),
            paths: vec![dir.path().to_path_buf()],
            form,
            ferret: Host {
                language: "es".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        make_wifi_from_form(&wifi_params).unwrap();
        let wifi_path = dir.path().join("WiFi-Casa Kiwi.png");
        assert!(wifi_path.is_file());

        // A code on a transparent background, and a file that cannot be read.
        let clear = dir.path().join("clear.png");
        let mut img = image::open(&png_path).unwrap().into_luma_alpha8();
        for p in img.pixels_mut() {
            p.0 = [0, 255 - p.0[0]];
        }
        img.save(&clear).unwrap();
        let bad = dir.path().join("bad.png");
        std::fs::write(&bad, "hello").unwrap();
        let shown = format!("{:?}", read_codes(&[clear, bad], "en").unwrap());
        assert!(
            shown.contains("1 code found") && shown.contains("bad.png"),
            "{shown}"
        );

        let read_resp = read_codes(&[png_path, svg_path, wifi_path], "es").unwrap();
        let text = format!("{read_resp:?}");
        assert!(text.contains("3 códigos encontrados"), "{text}");
        assert!(text.contains("https://jigonzalez930209.github.io/ferret/?q=kiwi"));
        assert!(text.contains("kiwi@ferret.example"));
        assert!(text.contains("Casa Kiwi") && text.contains("secreto;123"));
    }
}
