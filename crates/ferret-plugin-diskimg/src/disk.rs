//! The disk inside an image: how each kind keeps its pieces.
use std::cell::RefCell;
use std::fs::File;
use std::io::{self, Error, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::rc::Rc;

/// The largest table of pieces that is read: enough for disks of many terabytes.
const MAX_TABLE: u64 = 64 * 1024 * 1024;
/// Small reads are made of blocks of this size, and some are kept.
const BLOCK: u64 = 32 * 1024;
const KEPT: usize = 32;

fn bad(text: &str) -> Error {
    Error::other(text)
}

/// Where a piece of the disk is.
enum Piece {
    Empty,
    At(u64),
    /// Packed, with its size: it is unpacked whole, from the start of the piece.
    Packed(u64, usize),
}

enum Layout {
    Plain,
    /// The place of each piece of the same size, 0 for the empty ones.
    Table {
        places: Vec<u64>,
        size: u64,
    },
    /// The tables of the second level are read when they are needed.
    Qcow {
        first: Vec<u64>,
        bits: u32,
        second: Vec<(u64, Vec<u64>)>,
    },
    /// Packed pieces, each after its size.
    Stream {
        places: Vec<u64>,
        size: u64,
    },
}

pub struct Disk {
    file: File,
    layout: Layout,
    pub kind: &'static str,
    pub len: u64,
    /// What was not written when the program that used it stopped.
    pub unfinished: bool,
    unpacked: Option<(u64, Vec<u8>)>,
    kept: Vec<(u64, Vec<u8>)>,
}

fn at(file: &mut File, place: u64, len: usize) -> io::Result<Vec<u8>> {
    let mut out = vec![0; len];
    file.seek(SeekFrom::Start(place))?;
    file.read_exact(&mut out)?;
    Ok(out)
}

pub fn le(bytes: &[u8], at: usize, len: usize) -> u64 {
    let part = bytes.get(at..at + len).unwrap_or_default();
    part.iter().rev().fold(0, |n, b| n << 8 | u64::from(*b))
}

pub fn be(bytes: &[u8], at: usize, len: usize) -> u64 {
    let part = bytes.get(at..at + len).unwrap_or_default();
    part.iter().fold(0, |n, b| n << 8 | u64::from(*b))
}

/// Numbers one after another.
fn table(file: &mut File, place: u64, count: u64, wide: usize, big: bool) -> io::Result<Vec<u64>> {
    let bytes = count
        .checked_mul(wide as u64)
        .filter(|b| *b <= MAX_TABLE)
        .ok_or_else(|| bad("its table is too large"))?;
    let bytes = at(file, place, bytes as usize)?;
    let read = if big { be } else { le };
    Ok((0..count as usize)
        .map(|i| read(&bytes, i * wide, wide))
        .collect())
}

impl Disk {
    pub fn open(path: &Path) -> io::Result<Self> {
        let mut file = File::open(path)?;
        let size = file.metadata()?.len();
        let head = at(&mut file, 0, size.min(1024) as usize)?;
        let mut disk = Self {
            file,
            layout: Layout::Plain,
            kind: "",
            len: size,
            unfinished: false,
            unpacked: None,
            kept: Vec::new(),
        };
        if head.starts_with(b"QFI\xfb") {
            disk.qcow(&head)?;
        } else if head.starts_with(b"KDMV") {
            disk.vmdk(&head, size)?;
        } else if head.starts_with(b"# Disk DescriptorFile") {
            return Err(bad(
                "it only says where the disk is: the disk is in the other .vmdk files next to it",
            ));
        } else if head.starts_with(b"vhdxfile") {
            disk.vhdx()?;
        } else if size >= 1024 {
            let tail = at(&mut disk.file, size - 512, 512)?;
            if tail.starts_with(b"conectix") {
                disk.vhd(&tail, size)?;
            }
        }
        Ok(disk)
    }

    fn vhd(&mut self, tail: &[u8], size: u64) -> io::Result<()> {
        self.kind = "VHD";
        self.len = be(tail, 48, 8);
        match be(tail, 60, 4) {
            2 => self.len = self.len.min(size - 512),
            3 => {
                let head = at(&mut self.file, be(tail, 16, 8), 1024)?;
                let (count, block) = (be(&head, 28, 4), be(&head, 32, 4));
                if !head.starts_with(b"cxsparse") || !block.is_power_of_two() || block < 512 {
                    return Err(bad("its header is damaged"));
                }
                // What says which sectors are used goes before each piece.
                let map = (block / 512).div_ceil(8).next_multiple_of(512);
                let places = table(&mut self.file, be(&head, 16, 8), count, 4, true)?;
                let place = |p| if p == 0xffff_ffff { 0 } else { p * 512 + map };
                self.layout = Layout::Table {
                    places: places.into_iter().map(place).collect(),
                    size: block,
                };
            }
            _ => return Err(bad("it only has what changed from another disk")),
        }
        Ok(())
    }

    fn vhdx(&mut self) -> io::Result<()> {
        self.kind = "VHDX";
        let guid = |text: &str| -> Vec<u8> {
            let hex = |i: usize| u8::from_str_radix(text.get(i * 2..i * 2 + 2).unwrap_or(""), 16);
            (0..16).map(|i| hex(i).unwrap_or(0)).collect()
        };
        // The newer of its two headers says whether its log has things to write.
        let heads = [
            at(&mut self.file, 64 << 10, 64)?,
            at(&mut self.file, 128 << 10, 64)?,
        ];
        let newer = heads
            .iter()
            .filter(|h| h.starts_with(b"head"))
            .max_by_key(|h| le(h, 8, 8));
        self.unfinished = newer.is_some_and(|h| h[48..64].iter().any(|b| *b != 0));
        let regions = at(&mut self.file, 192 << 10, 64 << 10)?;
        if !regions.starts_with(b"regi") {
            return Err(bad("its header is damaged"));
        }
        let region = |id: &str| {
            let each = (0..le(&regions, 8, 4).min(2047) as usize).map(|i| 16 + i * 32);
            let mut found = each.filter(|e| regions[*e..e + 16] == guid(id)[..]);
            found
                .next()
                .map(|e| (le(&regions, e + 16, 8), le(&regions, e + 24, 4)))
        };
        let (Some((bat, bat_len)), Some((meta, _))) = (
            region("6677c22d23f600429d64115e9bfd4a08"),
            region("06a27c8b90479a4bb8fe575f050f886e"),
        ) else {
            return Err(bad("its header is damaged"));
        };
        let items = at(&mut self.file, meta, 64 << 10)?;
        let mut item = |id: &str| -> io::Result<Vec<u8>> {
            let each = (0..le(&items, 10, 2).min(2047) as usize).map(|i| 32 + i * 32);
            let mut found = each.filter(|e| items[*e..e + 16] == guid(id)[..]);
            let e = found.next().ok_or_else(|| bad("its header is damaged"))?;
            at(&mut self.file, meta + le(&items, e + 16, 4), 8)
        };
        let file = item("3767a1ca36fa434db3b633f0aa44e76b")?;
        let len = le(&item("2442a52f1bcd7648b2115dbed83bf4b8")?, 0, 8);
        let sector = le(&item("1dbf41816fa90947ba47f233a8faab5f")?, 0, 4);
        let block = le(&file, 0, 4);
        if le(&file, 4, 4) & 2 != 0 {
            return Err(bad("it only has what changed from another disk"));
        }
        if !block.is_power_of_two() || block < 1 << 20 || !matches!(sector, 512 | 4096) {
            return Err(bad("its header is damaged"));
        }
        // After so many pieces there is one that is not of the disk.
        let ratio = ((sector << 23) / block).max(1) as usize;
        let count = (len.div_ceil(block) as usize).saturating_mul(ratio + 1) / ratio + 1;
        let count = (count as u64).min(bat_len / 8);
        let places = table(&mut self.file, bat, count, 8, false)?;
        let own = places
            .iter()
            .enumerate()
            .filter(|(i, _)| i % (ratio + 1) != ratio);
        self.layout = Layout::Table {
            // 6 and 7 are those that are written.
            places: own
                .map(|(_, p)| if p & 7 >= 6 { p >> 20 << 20 } else { 0 })
                .collect(),
            size: block,
        };
        self.len = len;
        Ok(())
    }

    fn qcow(&mut self, head: &[u8]) -> io::Result<()> {
        self.kind = "QCOW2";
        let bits = be(head, 20, 4) as u32;
        if be(head, 4, 4) < 2 || !(9..=21).contains(&bits) {
            return Err(bad("it is of a version that is not known"));
        }
        if be(head, 8, 8) != 0 {
            return Err(bad("it only has what changed from another disk"));
        }
        if be(head, 32, 4) != 0 {
            return Err(bad("it is encrypted"));
        }
        // Pieces in another file, or of another shape; those packed with Zstandard fail apart.
        if be(head, 4, 4) >= 3 && be(head, 72, 8) & 0b1_0100 != 0 {
            return Err(bad("it uses things that are not known"));
        }
        let first = table(&mut self.file, be(head, 40, 8), be(head, 36, 4), 8, true)?;
        self.len = be(head, 24, 8);
        self.layout = Layout::Qcow {
            first,
            bits,
            second: Vec::new(),
        };
        Ok(())
    }

    fn vmdk(&mut self, head: &[u8], size: u64) -> io::Result<()> {
        self.kind = "VMDK";
        let mut head = head.to_vec();
        // One that was written in one go has its real header at the end.
        if le(&head, 56, 8) == u64::MAX {
            head = at(&mut self.file, size.saturating_sub(1024), 512)?;
            if !head.starts_with(b"KDMV") {
                return Err(bad("it is not whole"));
            }
        }
        let packed = le(&head, 8, 4) & 1 << 16 != 0;
        let (len, grain) = (le(&head, 12, 8), le(&head, 20, 8));
        let (each, tables) = (le(&head, 44, 4), le(&head, 56, 8));
        if !grain.is_power_of_two() || grain > 1 << 16 || each == 0 || each > 1 << 16 {
            return Err(bad("its header is damaged"));
        }
        if len.div_ceil(grain).saturating_mul(4) > MAX_TABLE {
            return Err(bad("its table is too large"));
        }
        let count = len.div_ceil(grain * each);
        let mut places = Vec::new();
        for place in table(&mut self.file, tables.saturating_mul(512), count, 4, false)? {
            if place == 0 {
                places.resize(places.len() + each as usize, 0);
            } else {
                places.extend(table(&mut self.file, place * 512, each, 4, false)?);
            }
        }
        // 1 is one of zeros.
        for place in &mut places {
            *place = if *place <= 1 { 0 } else { *place * 512 };
        }
        self.len = len.saturating_mul(512);
        let size = grain * 512;
        self.layout = if packed {
            Layout::Stream { places, size }
        } else {
            Layout::Table { places, size }
        };
        Ok(())
    }

    /// The piece with a byte of the disk, and where it starts and how long it is.
    fn find(&mut self, place: u64) -> io::Result<(Piece, u64, u64)> {
        let of = |places: &[u64], size: u64| {
            let found = places.get((place / size) as usize).copied();
            (found.unwrap_or(0), place / size * size, size)
        };
        Ok(match &mut self.layout {
            Layout::Plain => (Piece::At(0), 0, self.len),
            Layout::Table { places, size } => {
                let (found, start, size) = of(places, *size);
                let piece = if found == 0 {
                    Piece::Empty
                } else {
                    Piece::At(found)
                };
                (piece, start, size)
            }
            Layout::Stream { places, size } => {
                let (found, start, size) = of(places, *size);
                if found == 0 {
                    return Ok((Piece::Empty, start, size));
                }
                let head = at(&mut self.file, found, 12)?;
                (
                    Piece::Packed(found + 12, le(&head, 8, 4) as usize),
                    start,
                    size,
                )
            }
            Layout::Qcow {
                first,
                bits,
                second,
            } => {
                let size = 1u64 << *bits;
                let start = place & !(size - 1);
                let each = size / 8;
                let (one, two) = (place / size / each, (place / size % each) as usize);
                let entry = first.get(one as usize).copied().unwrap_or(0) & 0x00ff_ffff_ffff_fe00;
                if entry == 0 {
                    return Ok((Piece::Empty, start, size));
                }
                let known = match second.iter().position(|(p, _)| *p == entry) {
                    Some(i) => i,
                    None => {
                        if second.len() >= 16 {
                            second.remove(0);
                        }
                        second.push((entry, table(&mut self.file, entry, each, 8, true)?));
                        second.len() - 1
                    }
                };
                let entry = second[known].1[two];
                let piece = if entry >> 62 & 1 == 1 {
                    let split = 62 - (*bits - 8);
                    let from = entry & ((1 << split) - 1);
                    let sectors = (entry >> split & ((1 << (*bits - 8)) - 1)) + 1;
                    Piece::Packed(from, (sectors * 512 - from % 512) as usize)
                } else {
                    match entry & 0x00ff_ffff_ffff_fe00 {
                        0 => Piece::Empty,
                        _ if entry & 1 == 1 => Piece::Empty,
                        found => Piece::At(found),
                    }
                };
                (piece, start, size)
            }
        })
    }

    fn unpack(&mut self, from: u64, packed: usize, start: u64, size: u64) -> io::Result<()> {
        if packed as u64 > size * 2 + 1024 {
            return Err(bad("a piece is damaged"));
        }
        // The last one may end before the sector does.
        let mut bytes = Vec::new();
        self.file.seek(SeekFrom::Start(from))?;
        Read::by_ref(&mut self.file)
            .take(packed as u64)
            .read_to_end(&mut bytes)?;
        let mut out = Vec::new();
        if matches!(self.layout, Layout::Stream { .. }) {
            flate2::read::ZlibDecoder::new(&bytes[..])
                .take(size)
                .read_to_end(&mut out)?;
        } else {
            let mut from = flate2::read::DeflateDecoder::new(&bytes[..]).take(size);
            from.read_to_end(&mut out)
                .map_err(|_| bad("it is packed in a way that is not known"))?;
        }
        out.resize(size as usize, 0);
        self.unpacked = Some((start, out));
        Ok(())
    }

    /// Straight from the image.
    fn copy(&mut self, mut place: u64, mut to: &mut [u8]) -> io::Result<()> {
        while !to.is_empty() {
            let (piece, start, size) = self.find(place)?;
            let inside = place - start;
            let now = (size - inside).min(to.len() as u64) as usize;
            if now == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            let (part, rest) = to.split_at_mut(now);
            match piece {
                Piece::Empty => part.fill(0),
                Piece::At(from) => {
                    self.file
                        .seek(SeekFrom::Start(from.saturating_add(inside)))?;
                    self.file.read_exact(part)?;
                }
                Piece::Packed(from, packed) => {
                    if self.unpacked.as_ref().is_none_or(|(s, _)| *s != start) {
                        self.unpack(from, packed, start, size)?;
                    }
                    if let Some((_, whole)) = &self.unpacked {
                        part.copy_from_slice(&whole[inside as usize..inside as usize + now]);
                    }
                }
            }
            to = rest;
            place += now as u64;
        }
        Ok(())
    }

    /// Fills `to` with what is in a place of the disk.
    pub fn read_at(&mut self, place: u64, to: &mut [u8]) -> io::Result<()> {
        let end = place.checked_add(to.len() as u64);
        if end.is_none_or(|e| e > self.len) {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if to.len() as u64 >= BLOCK {
            return self.copy(place, to);
        }
        let mut done = 0;
        while done < to.len() {
            let now = place + done as u64;
            let start = now / BLOCK * BLOCK;
            let i = match self.kept.iter().position(|(s, _)| *s == start) {
                Some(i) => i,
                None => {
                    let mut block = vec![0; BLOCK.min(self.len - start) as usize];
                    self.copy(start, &mut block)?;
                    if self.kept.len() >= KEPT {
                        self.kept.remove(0);
                    }
                    self.kept.push((start, block));
                    self.kept.len() - 1
                }
            };
            let from = &self.kept[i].1[(now - start) as usize..];
            let count = from.len().min(to.len() - done);
            to[done..done + count].copy_from_slice(&from[..count]);
            done += count;
        }
        Ok(())
    }
}

/// A part of the disk, to read as if it were a file.
#[derive(Clone)]
pub struct Volume {
    disk: Rc<RefCell<Disk>>,
    pub start: u64,
    pub len: u64,
    place: u64,
}

impl Volume {
    pub fn whole(disk: Disk) -> Self {
        let len = disk.len;
        Self {
            disk: Rc::new(RefCell::new(disk)),
            start: 0,
            len,
            place: 0,
        }
    }

    /// None when it is not inside.
    pub fn part(&self, start: u64, len: u64) -> Option<Self> {
        let end = start.checked_add(len)?;
        (start < self.len && len > 0).then(|| Self {
            disk: self.disk.clone(),
            start: self.start + start,
            // An image may be cut after the last file.
            len: end.min(self.len) - start,
            place: 0,
        })
    }

    pub fn fill(&self, place: u64, to: &mut [u8]) -> io::Result<()> {
        if place
            .checked_add(to.len() as u64)
            .is_none_or(|e| e > self.len)
        {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.disk.borrow_mut().read_at(self.start + place, to)
    }

    pub fn bytes(&self, place: u64, len: usize) -> io::Result<Vec<u8>> {
        let mut out = vec![0; len];
        self.fill(place, &mut out)?;
        Ok(out)
    }

    pub fn has(&self, place: u64, what: &[u8]) -> bool {
        self.bytes(place, what.len()).is_ok_and(|b| b == what)
    }
}

impl Read for Volume {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        let now = self.len.saturating_sub(self.place).min(to.len() as u64) as usize;
        self.fill(self.place, &mut to[..now])?;
        self.place += now as u64;
        Ok(now)
    }
}

impl Seek for Volume {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let place = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
            SeekFrom::Current(n) => self.place.checked_add_signed(n),
        };
        self.place = place.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.place)
    }
}

/// What reads FAT asks for it, but an image is never changed.
impl Write for Volume {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::PermissionDenied.into())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl ext4_view::Ext4Read for Volume {
    fn read(
        &mut self,
        place: u64,
        to: &mut [u8],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        Ok(self.fill(place, to)?)
    }
}
