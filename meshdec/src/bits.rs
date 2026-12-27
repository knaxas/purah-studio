#[derive(Clone, Default)]
pub struct Bits {
    data: std::rc::Rc<[u8]>,
    pos: isize,
    rest: u64,
    valid: u32,
    forward: bool,
}

impl Bits {
    pub fn new(data: std::rc::Rc<[u8]>, pos: isize, forward: bool) -> Self {
        Self {
            data,
            pos,
            rest: 0,
            valid: 0,
            forward,
        }
    }

    fn load(&self) -> u64 {
        let mut bytes = [0u8; 8];
        if let Ok(pos) = usize::try_from(self.pos)
            && let Some(part) = self.data.get(pos..pos + 8)
        {
            bytes.copy_from_slice(part);
        } else {
            for (i, byte) in bytes.iter_mut().enumerate() {
                let at = self.pos + i as isize;
                if at >= 0 {
                    *byte = self.data.get(at as usize).copied().unwrap_or(0);
                }
            }
        }
        if self.forward {
            u64::from_be_bytes(bytes)
        } else {
            u64::from_le_bytes(bytes)
        }
    }

    #[inline]
    pub fn peek(&mut self) -> u64 {
        self.rest |= self.load() >> self.valid;
        let step = (self.valid >> 3 ^ 7) as isize;
        self.pos += if self.forward { step } else { -step };
        self.valid |= 0x38;
        self.rest
    }

    #[inline]
    pub fn skip(&mut self, count: u32) {
        assert!(count <= self.valid, "bit stream is broken");
        self.valid -= count;
        self.rest = if count == 64 { 0 } else { self.rest << count };
    }

    #[inline]
    pub fn read(&mut self, count: u32) -> u32 {
        if count == 0 {
            return 0;
        }
        let value = self.peek();
        self.skip(count);
        (value >> (64 - count)) as u32
    }

    pub fn zeroes(&mut self) -> u32 {
        let count = self.peek().leading_zeros();
        self.skip(count + 1);
        count
    }

    #[inline]
    pub fn golomb(&mut self, k: u32) -> u32 {
        let value = self.peek();
        let count = k + value.leading_zeros() * 2 + 1;
        self.skip(count);
        ((value >> (64 - count)) as u32).wrapping_sub(1 << k)
    }
}

pub struct Frame {
    pub data: std::rc::Rc<[u8]>,
    pub pos: usize,
    pub bits: [Bits; 3],
}

impl Frame {
    pub fn byte(&mut self) -> u8 {
        self.pos += 1;
        self.data[self.pos - 1]
    }

    pub fn take(&mut self, count: usize) -> &[u8] {
        self.pos += count;
        &self.data[self.pos - count..self.pos]
    }

    pub fn number(&mut self) -> u32 {
        let mut value = 0u32;
        loop {
            let byte = self.byte();
            value = value << 7 | u32::from(byte & 0x7f);
            if byte < 0x80 {
                return value;
            }
        }
    }

    pub fn number_low_first(&mut self) -> u32 {
        let mut value = 0u32;
        let mut shift = 0;
        loop {
            let byte = self.byte();
            value |= u32::from(byte & 0x7f) << shift;
            shift += 7;
            if byte < 0x80 {
                return value;
            }
        }
    }
}
