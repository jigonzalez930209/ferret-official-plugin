//! Big-endian reading with bounds checks.

pub struct Reader<'a> {
    pub data: &'a [u8],
    pub pos: usize,
}

const SHORT: &str = "The file ends too early";

impl<'a> Reader<'a> {
    pub fn at(data: &'a [u8], pos: usize) -> Self {
        Self { data, pos }
    }

    pub fn take(&mut self, len: usize) -> Result<&'a [u8], String> {
        let end = self.pos.checked_add(len).ok_or(SHORT)?;
        let out = self.data.get(self.pos..end).ok_or(SHORT)?;
        self.pos = end;
        Ok(out)
    }

    pub fn array<const N: usize>(&mut self) -> Result<[u8; N], String> {
        self.take(N)?.try_into().map_err(|_| SHORT.to_owned())
    }

    pub fn u8(&mut self) -> Result<u8, String> {
        Ok(self.array::<1>()?[0])
    }

    pub fn u16(&mut self) -> Result<u16, String> {
        self.array().map(u16::from_be_bytes)
    }

    pub fn u32(&mut self) -> Result<u32, String> {
        self.array().map(u32::from_be_bytes)
    }

    /// A length or position: 8 bytes in the big variants of both formats, else 4.
    pub fn size(&mut self, wide: bool) -> Result<usize, String> {
        let n = if wide {
            self.array().map(u64::from_be_bytes)?
        } else {
            u64::from(self.u32()?)
        };
        usize::try_from(n).map_err(|_| SHORT.to_owned())
    }
}
