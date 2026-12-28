use crate::{Error, Result};

#[derive(Clone, Copy)]
pub struct Reader<'a> {
    pub data: &'a [u8],
    pub big: bool,
}

macro_rules! read {
    ($name:ident, $ty:ty) => {
        pub fn $name(&self, at: usize) -> Result<$ty> {
            let bytes = self.array(at)?;
            Ok(if self.big {
                <$ty>::from_be_bytes(bytes)
            } else {
                <$ty>::from_le_bytes(bytes)
            })
        }
    };
}

impl<'a> Reader<'a> {
    pub fn little(data: &'a [u8]) -> Self {
        Self { data, big: false }
    }

    read!(u16, u16);
    read!(u32, u32);
    read!(u64, u64);

    pub fn u8(&self, at: usize) -> Result<u8> {
        self.data.get(at).copied().ok_or(Error::Truncated(at))
    }

    pub fn f32(&self, at: usize) -> Result<f32> {
        self.u32(at).map(f32::from_bits)
    }

    pub fn offset(&self, at: usize) -> Result<usize> {
        Ok(self.u32(at)? as usize)
    }

    pub fn u24(&self, at: usize) -> Result<u32> {
        let [a, b, c] = self.array(at)?;
        Ok(if self.big {
            u32::from_be_bytes([0, a, b, c])
        } else {
            u32::from_le_bytes([a, b, c, 0])
        })
    }

    pub fn array<const N: usize>(&self, at: usize) -> Result<[u8; N]> {
        let bytes = self.slice(at, N)?;
        Ok(bytes.try_into().expect("Länge ist geprüft"))
    }

    pub fn slice(&self, at: usize, len: usize) -> Result<&'a [u8]> {
        at.checked_add(len)
            .and_then(|end| self.data.get(at..end))
            .ok_or(Error::Truncated(at))
    }

    pub fn c_bytes(&self, at: usize) -> Result<&'a [u8]> {
        let rest = self.data.get(at..).ok_or(Error::Truncated(at))?;
        let len = rest
            .iter()
            .position(|b| *b == 0)
            .ok_or(Error::Truncated(self.data.len()))?;
        Ok(&rest[..len])
    }

    pub fn c_str(&self, at: usize) -> Result<&'a str> {
        std::str::from_utf8(self.c_bytes(at)?)
            .map_err(|_| Error::Invalid(format!("Invalid text at byte {at:#x}")))
    }
}

pub(crate) struct Writer {
    pub data: Vec<u8>,
    pub big: bool,
}

impl Writer {
    pub fn new(big: bool) -> Self {
        Self {
            data: Vec::new(),
            big,
        }
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn u8(&mut self, v: u8) {
        self.data.push(v);
    }

    pub fn u16(&mut self, v: u16) {
        self.bytes(&if self.big {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        });
    }

    pub fn u24(&mut self, v: u32) {
        let b = v.to_le_bytes();
        self.bytes(&if self.big {
            [b[2], b[1], b[0]]
        } else {
            [b[0], b[1], b[2]]
        });
    }

    pub fn u32(&mut self, v: u32) {
        self.bytes(&if self.big {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        });
    }

    pub fn u64(&mut self, v: u64) {
        self.bytes(&if self.big {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        });
    }

    pub fn bytes(&mut self, v: &[u8]) {
        self.data.extend_from_slice(v);
    }

    pub fn align(&mut self, to: usize) {
        self.data.resize(self.data.len().next_multiple_of(to), 0);
    }

    pub fn set_u32(&mut self, at: usize, v: u32) {
        let bytes = if self.big {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        };
        self.data[at..at + 4].copy_from_slice(&bytes);
    }
}
