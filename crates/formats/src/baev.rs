use crate::{
    Error, Result,
    bytes::Reader,
    invalid,
    tree::{Fields, Node},
};

const TYPE_NAME: &[u8] = b"Nintendo.AnimationEvent.";

pub fn is_baev(data: &[u8]) -> bool {
    data.get(0x28..0x28 + TYPE_NAME.len()) == Some(TYPE_NAME)
}

struct Array {
    start: usize,
    count: usize,
    size: usize,
}

impl Array {
    fn read(r: &Reader<'_>, at: usize, size: usize) -> Result<Self> {
        let array = Self {
            start: pointer(r, at)?,
            count: r.offset(at + 8)?,
            size: r.offset(at + 12)?,
        };
        if array.count > 0 && array.size != size {
            return invalid(format!("Unknown layout at byte {at:#x}"));
        }
        r.slice(array.start, array.count.saturating_mul(size))?;
        Ok(array)
    }

    fn items(&self) -> impl Iterator<Item = usize> {
        let (start, size) = (self.start, self.size);
        (0..self.count).map(move |i| start + i * size)
    }
}

fn pointer(r: &Reader<'_>, at: usize) -> Result<usize> {
    usize::try_from(r.u64(at)?).map_err(|_| Error::Truncated(at))
}

fn parameters(r: &Reader<'_>, at: usize) -> Result<Node> {
    let mut out = Vec::new();
    for place in Array::read(r, at, 8)?.items() {
        let at = pointer(r, place)?;
        let value = at + 8;
        out.push(match r.u32(at)? {
            0 => Node::s32(value, r.u32(value)?),
            1 => Node::f32(value, r.u32(value)?),
            3 => {
                let part = |i: usize| Ok(Node::f32(value + i * 4, r.u32(value + i * 4)?));
                Node::List(vec![part(0)?, part(1)?, part(2)?])
            }
            5 => Node::text(value, r.c_str(pointer(r, value)?)?),
            kind => Node::fixed(format!("Type {kind}")),
        });
    }
    Ok(Node::List(out))
}

pub fn read(data: &[u8]) -> Result<Node> {
    let r = Reader::little(data);
    if r.offset(8)? != data.len() || r.u32(0x100)? != 0x1_0000 {
        return invalid("This BAEV version is unknown");
    }
    let mut out = Vec::new();
    for at in Array::read(&r, 0x120, 0x18)?.items() {
        let mut animation = Fields::default();
        // die datei kennt nur den hash vom namen
        let hash = r.u32(at + 0x10)?;
        animation.add("Animation", Node::fixed(format!("{hash:#010x}")));
        animation.add("Frames", Node::fixed(r.u32(at + 0x14)?));
        let mut events = Vec::new();
        for at in Array::read(&r, at, 0x30)?.items() {
            let mut event = Fields::default();
            event.add("Name", Node::name(r.c_str(pointer(&r, at)?)?));
            let mut single = Vec::new();
            for at in Array::read(&r, at + 8, 0x18)?.items() {
                let mut one = Fields::default();
                one.add("Frame", Node::f32(at + 16, r.u32(at + 16)?));
                one.add("Values", parameters(&r, at)?);
                single.push(one.done());
            }
            event.add("Moments", Node::List(single));
            let mut held = Vec::new();
            for at in Array::read(&r, at + 0x18, 0x18)?.items() {
                let mut one = Fields::default();
                one.add("from", Node::f32(at + 16, r.u32(at + 16)?));
                one.add("to", Node::f32(at + 20, r.u32(at + 20)?));
                one.add("Values", parameters(&r, at)?);
                held.push(one.done());
            }
            event.add("Periods", Node::List(held));
            events.push(event.done());
        }
        animation.add("Events", Node::List(events));
        out.push(animation.done());
    }
    Ok(Node::Map(vec![("Animations".into(), Node::List(out))]))
}

/// Der Textbereich ist der letzte Abschnitt, also hinten anhängen und die zwei Größen anpassen.
pub fn add_text(data: &mut Vec<u8>, at: usize, text: &str) -> Result<()> {
    let r = Reader::little(data);
    let (start, size) = (r.offset(0xd4)?, r.offset(0xd8)?);
    if r.slice(0xd0, 4)? != b"BFSI" || start + size != data.len() {
        return invalid("The text area has an unknown layout");
    }
    let place = data.len();
    data.extend(text.as_bytes());
    data.push(0);
    let size = (data.len() - start) as u32;
    let total = data.len() as u32;
    data[8..12].copy_from_slice(&total.to_le_bytes());
    data[0xd8..0xdc].copy_from_slice(&size.to_le_bytes());
    data[at..at + 8].copy_from_slice(&(place as u64).to_le_bytes());
    Ok(())
}
