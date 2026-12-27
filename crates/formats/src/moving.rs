//! Datei mit bekannten Adressen, in die man mittendrin was einfügen oder rausnehmen kann
use std::collections::BTreeMap;

use crate::{Error, Result};

pub struct Moving {
    pub data: Vec<u8>,
    /// Stelle und wie viele Bits davon die Adresse sind
    pointers: BTreeMap<usize, u8>,
}

impl Moving {
    pub fn new(data: Vec<u8>) -> Self {
        Self {
            data,
            pointers: BTreeMap::new(),
        }
    }

    pub fn pointers(&self) -> impl Iterator<Item = usize> {
        self.pointers.keys().copied()
    }

    pub fn u16(&self, at: usize) -> Result<usize> {
        let bytes = self.data.get(at..at + 2).ok_or(Error::Truncated(at))?;
        Ok(usize::from(u16::from_le_bytes([bytes[0], bytes[1]])))
    }

    pub fn u32(&self, at: usize) -> Result<usize> {
        let bytes = self.data.get(at..at + 4).ok_or(Error::Truncated(at))?;
        Ok(u32::from_le_bytes(bytes.try_into().expect("4 Bytes")) as usize)
    }

    pub fn u8(&self, at: usize) -> Result<usize> {
        let byte = self.data.get(at).ok_or(Error::Truncated(at))?;
        Ok(usize::from(*byte))
    }

    pub fn set_u16(&mut self, at: usize, v: usize) {
        self.data[at..at + 2].copy_from_slice(&(v as u16).to_le_bytes());
    }

    pub fn set_u32(&mut self, at: usize, v: usize) {
        self.data[at..at + 4].copy_from_slice(&(v as u32).to_le_bytes());
    }

    /// Merkt sich, dass hier eine Adresse steht, und gibt sie zurück.
    pub fn pointer(&mut self, at: usize, bits: u8) -> Result<usize> {
        self.pointers.insert(at, bits);
        self.target(at)
    }

    pub fn target(&self, at: usize) -> Result<usize> {
        let bits = self.pointers.get(&at).copied().unwrap_or(32);
        let v = self.u32(at)?;
        let v = if bits == 24 { v & 0xff_ffff } else { v };
        if v > self.data.len() || bits == 64 && self.u32(at + 4)? != 0 {
            return Err(Error::Truncated(at));
        }
        Ok(v)
    }

    pub fn set_target(&mut self, at: usize, to: usize) {
        let to = match self.pointers.get(&at) {
            Some(24) => self.u32(at).unwrap_or(0) & !0xff_ffff | to,
            _ => to,
        };
        self.set_u32(at, to);
    }

    /// Ersetzt `len` Bytes. Adressen, die genau auf `at` zeigen, bleiben dort, außer es wird nur
    /// eingefügt und `before` ist gesetzt: Dann zeigen sie weiter auf das, was vorher da stand.
    pub fn splice(&mut self, at: usize, len: usize, new: &[u8], before: bool) -> Result<()> {
        let end = at + len;
        if end > self.data.len() {
            return Err(Error::Truncated(at));
        }
        let place = |old: usize| old + new.len() - len;
        let mut pointers = BTreeMap::new();
        let mut changes = Vec::new();
        for (from, bits) in &self.pointers {
            if (at..end).contains(from) {
                continue;
            }
            let target = self.target(*from)?;
            if target > at && target < end {
                return Err(Error::Invalid(
                    "Something else still needs this part".into(),
                ));
            }
            let moves = target > at || target == at && len == 0 && before;
            changes.push((*from, if moves { place(target) } else { target }));
            pointers.insert(if *from >= end { place(*from) } else { *from }, *bits);
        }
        for (from, to) in changes {
            self.set_target(from, to);
        }
        self.data.splice(at..end, new.iter().copied());
        self.pointers = pointers;
        Ok(())
    }
}
