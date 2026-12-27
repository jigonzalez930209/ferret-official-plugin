//! What the images of a TIFF are: which channel, height and moment each one is, the size of
//! a pixel and the names and colors of the channels.

use crate::tiff::{Image, Tiff, tag};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Channel {
    pub name: String,
    pub color: Option<[u8; 3]>,
}

/// Where the numbers of one plane are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Source {
    pub image: usize,
    pub sample: usize,
    /// How far its data is from where the image says.
    pub shift: u64,
}

#[derive(Debug, Default)]
pub struct Series {
    /// The program that wrote it.
    pub program: &'static str,
    pub channels: Vec<Channel>,
    pub slices: usize,
    pub times: usize,
    /// The planes in order: channels first, then heights, then moments.
    planes: Vec<Option<Source>>,
    /// The sides of a pixel, the distance between heights, and their unit.
    pub pixel: Option<(f64, f64, String)>,
    pub depth: Option<f64>,
}

impl Series {
    fn new(program: &'static str, sizes: [usize; 3]) -> Option<Self> {
        let [channels, slices, times] = sizes.map(|s| s.max(1));
        let all = channels.checked_mul(slices)?.checked_mul(times)?;
        (channels <= 64 && all <= 200_000).then(|| Self {
            program,
            channels: vec![Channel::default(); channels],
            slices,
            times,
            planes: vec![None; all],
            ..Default::default()
        })
    }

    fn put(&mut self, [c, z, t]: [usize; 3], source: Source) {
        if c >= self.channels.len() || z >= self.slices || t >= self.times {
            return;
        }
        let at = (t * self.slices + z) * self.channels.len() + c;
        if let Some(place) = self.planes.get_mut(at) {
            *place = Some(source);
        }
    }

    pub fn source(&self, channel: usize, slice: usize, time: usize) -> Option<Source> {
        let at = (time * self.slices + slice) * self.channels.len() + channel;
        self.planes.get(at).copied().flatten()
    }

    fn found(self) -> Option<Self> {
        self.planes.iter().any(Option::is_some).then_some(self)
    }
}

/// What the file says about its images, if it says something.
pub fn find(tiff: &mut Tiff, own_name: &str) -> Option<Series> {
    let first = tiff.images.first()?.clone();
    if let Some(found) = lsm(tiff, &first) {
        return Some(found);
    }
    let text = tiff.text(&first, tag::DESCRIPTION)?;
    if text.starts_with("ImageJ=") {
        image_j(tiff, &first, &text)
    } else if text.contains("<OME") {
        ome(tiff, &text, own_name)
    } else {
        None
    }
}

fn image_j(tiff: &mut Tiff, first: &Image, text: &str) -> Option<Series> {
    let get = |key: &str| {
        let lines = text.lines().filter_map(|l| l.split_once('='));
        lines
            .filter(|(k, _)| *k == key)
            .map(|(_, v)| v.trim())
            .next()
    };
    let count = |key: &str| {
        get(key)
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(1)
            .max(1)
    };
    let images = count("images");
    let mut sizes = [count("channels"), count("slices"), count("frames")];
    if sizes.iter().try_fold(1usize, |a, b| a.checked_mul(*b)) != Some(images) {
        sizes = [1, images, 1];
    }
    // An RGB picture has its three colors in each image.
    if first.samples > 1 {
        return None;
    }
    let mut out = Series::new("ImageJ", sizes)?;
    // It describes only the first image of a stack of more than 4 GB.
    let apart = if tiff.images.len() == 1 && images > 1 {
        tiff.loose(first, images)
    } else {
        None
    };
    for i in 0..images {
        let source = match apart {
            Some(size) => Source {
                image: 0,
                sample: 0,
                shift: i as u64 * size,
            },
            None if i < tiff.images.len() => Source {
                image: i,
                sample: 0,
                shift: 0,
            },
            None => break,
        };
        let [c, z, _] = sizes;
        out.put([i % c, i / c % z, i / c / z], source);
    }
    let unit = match get("unit").unwrap_or_default() {
        "micron" | "um" | "\\u00B5m" => "µm".into(),
        "" | "pixel" | "pixels" => String::new(),
        unit if unit.eq_ignore_ascii_case("inch") => String::new(),
        unit => unit.replace("\\u00B5", "µ"),
    };
    let x = tiff.fraction(first, tag::X_RESOLUTION);
    let y = tiff.fraction(first, tag::X_RESOLUTION + 1);
    if let (Some(x), false) = (x.filter(|x| *x > 0.0), unit.is_empty()) {
        let y = y.filter(|y| *y > 0.0).unwrap_or(x);
        out.pixel = Some((1.0 / x, 1.0 / y, unit));
        out.depth = get("spacing").and_then(|s| s.parse().ok());
    }
    out.found()
}

fn ome(tiff: &Tiff, text: &str, own_name: &str) -> Option<Series> {
    let text = text.trim_start_matches('\u{feff}').trim_end_matches('\0');
    let doc = roxmltree::Document::parse(text).ok()?;
    let pixels = doc.descendants().find(|n| n.has_tag_name_ns("Pixels"))?;
    let size = |key: &str| {
        pixels
            .attribute(key)
            .and_then(|v| v.parse().ok())
            .unwrap_or(1)
    };
    let sizes: [usize; 3] = [size("SizeC"), size("SizeZ"), size("SizeT")];
    let named: Vec<_> = pixels
        .children()
        .filter(|n| n.has_tag_name_ns("Channel"))
        .collect();
    // A channel with three samples is an ordinary picture in color.
    let samples = tiff.images.first().map_or(1, |i| i.samples);
    let color = named
        .iter()
        .any(|n| n.attribute("SamplesPerPixel").is_some_and(|s| s != "1"));
    if color {
        return None;
    }
    let mut out = Series::new("OME-TIFF", sizes)?;
    for (channel, node) in out.channels.iter_mut().zip(&named) {
        channel.name = node.attribute("Name").unwrap_or_default().trim().into();
        let color = node
            .attribute("Color")
            .and_then(|c| c.parse::<i64>().ok())
            .map(|c| {
                let [r, g, b, _] = (c as u32).to_be_bytes();
                [r, g, b]
            });
        channel.color = color.filter(|c| *c != [0; 3]);
    }
    let sizes = [out.channels.len(), out.slices, out.times];
    let order: Vec<usize> = pixels
        .attribute("DimensionOrder")
        .unwrap_or("XYCZT")
        .chars()
        .filter_map(|c| "CZT".find(c))
        .collect();
    let order = match order.as_slice() {
        [a, b, c] if a != b && b != c && a != c => [*a, *b, *c],
        _ => [0, 1, 2],
    };
    let all: usize = sizes.iter().product();
    // The place of a plane counted in the order of the file, and the other way round.
    let place = |mut n: usize| {
        let mut at = [0; 3];
        for dimension in order {
            at[dimension] = n % sizes[dimension];
            n /= sizes[dimension];
        }
        at
    };
    let count = |at: [usize; 3]| {
        let mut unit = 1;
        let mut n = 0;
        for dimension in order {
            n += at[dimension] * unit;
            unit *= sizes[dimension];
        }
        n
    };
    let images: Vec<usize> = (0..tiff.images.len())
        .filter(|i| !tiff.images[*i].reduced)
        .collect();
    let mut put = |n: usize, image: usize| {
        for sample in 0..samples {
            let source = Source {
                image,
                sample,
                shift: 0,
            };
            if n + sample < all {
                out.put(place(n + sample), source);
            }
        }
    };
    let mut described = false;
    for data in pixels.children().filter(|n| n.has_tag_name_ns("TiffData")) {
        let get = |key: &str| {
            data.attribute(key)
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(0)
        };
        // Planes that are in another file of the same experiment.
        let elsewhere = data
            .children()
            .filter_map(|n| n.attribute("FileName"))
            .any(|name| !own_name.is_empty() && name != own_name);
        described = true;
        if elsewhere {
            continue;
        }
        let from = count([get("FirstC"), get("FirstZ"), get("FirstT")]);
        let begin = get("IFD");
        let several = match data.attribute("PlaneCount") {
            Some(n) => n.parse().unwrap_or(1),
            None if data.has_attribute("IFD") => 1,
            None => images.len(),
        };
        for i in 0..several.min(images.len().saturating_sub(begin)) {
            if let Some(image) = images.get(begin + i) {
                put(from + i * samples, *image);
            }
        }
    }
    if !described || out.planes.iter().all(Option::is_none) {
        for (i, image) in images.iter().enumerate() {
            for sample in 0..samples {
                let at = i * samples + sample;
                if at < all {
                    let source = Source {
                        image: *image,
                        sample,
                        shift: 0,
                    };
                    out.put(place(at), source);
                }
            }
        }
    }
    let length = |key: &str| {
        pixels
            .attribute(key)
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| *v > 0.0)
    };
    if let Some(x) = length("PhysicalSizeX") {
        let unit = pixels.attribute("PhysicalSizeXUnit").unwrap_or("µm");
        let y = length("PhysicalSizeY").unwrap_or(x);
        out.pixel = Some((x, y, unit.into()));
        let same = pixels.attribute("PhysicalSizeZUnit").unwrap_or("µm") == unit;
        out.depth = length("PhysicalSizeZ").filter(|_| same);
    }
    out.found()
}

/// The files of the Zeiss confocal microscopes, `.lsm`.
fn lsm(tiff: &mut Tiff, first: &Image) -> Option<Series> {
    let info = tiff.blob(first, tag::LSM)?;
    let whole = |at: usize| {
        let bytes = info.get(at..at + 4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    let real = |at: usize| {
        let bytes = info.get(at..at + 8)?;
        let value = f64::from_le_bytes(bytes.try_into().ok()?);
        (value > 0.0 && value.is_finite()).then_some(value)
    };
    if !matches!(whole(0)?, 0x0300_494C | 0x0400_494C) {
        return None;
    }
    let sizes = [whole(20)?, whole(16)?, whole(24)?].map(|n| n as usize);
    let mut out = Series::new("Zeiss LSM", sizes)?;
    // Between two images there is a small copy of the first.
    let images = (0..tiff.images.len()).filter(|i| !tiff.images[*i].reduced);
    for (i, image) in images.enumerate() {
        for sample in 0..out.channels.len() {
            let source = Source {
                image,
                sample,
                shift: 0,
            };
            out.put([sample, i % out.slices, i / out.slices], source);
        }
    }
    if let Some((x, y)) = real(40).zip(real(48)) {
        out.pixel = Some((x * 1e6, y * 1e6, "µm".into()));
        out.depth = real(56).map(|z| z * 1e6);
    }
    if let Some(at) = whole(108).filter(|at| *at != 0) {
        lsm_channels(tiff, u64::from(at), &mut out.channels);
    }
    out.found()
}

fn lsm_channels(tiff: &mut Tiff, at: u64, channels: &mut [Channel]) -> Option<()> {
    let number = |b: &[u8], at: usize| {
        let bytes = b.get(at..at + 4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?) as usize)
    };
    let size = number(&tiff.piece(at, 4)?, 0)?.min(1 << 20);
    let block = tiff.piece(at, size as u64)?;
    let (colors, mut names) = (number(&block, 12)?, number(&block, 16)?);
    for (i, channel) in channels.iter_mut().enumerate() {
        if let Some([r, g, b]) = block.get(colors + i * 4..colors + i * 4 + 3) {
            channel.color = Some([*r, *g, *b]).filter(|c| *c != [0; 3]);
        }
        let length = number(&block, names)?;
        let name = block.get(names + 4..names.checked_add(4 + length)?)?;
        let name = String::from_utf8_lossy(name);
        channel.name = name.trim_matches(['\0', ' ']).into();
        names += 4 + length;
    }
    Some(())
}

trait Named {
    fn has_tag_name_ns(&self, name: &str) -> bool;
}

impl Named for roxmltree::Node<'_, '_> {
    /// The namespace of OME changes with each version.
    fn has_tag_name_ns(&self, name: &str) -> bool {
        self.is_element() && self.tag_name().name() == name
    }
}
