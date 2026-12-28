use crate::{
    Error, Result,
    ainb::{Pool, variables},
    bytes::Reader,
    invalid,
    tree::{Fields, Node},
};

/// Wie ein Knoten aussieht: Name der Art, wo die Verbindungen stehen und was an jeder dranhängt
pub fn layout(kind: u16) -> Option<(&'static str, Option<usize>, &'static [Field])> {
    use Field::{F32, Int, Tag, Text};
    Some(match kind {
        1 => ("FloatSelector", Some(0x18), &[F32("from"), F32("to")]),
        2 => ("StringSelector", Some(0x18), &[Text("Value")]),
        3 => ("SkeletalAnimation", Some(0x24), &[]),
        6 => (
            "OneDimensionalBlender",
            Some(0x10),
            &[F32("from"), F32("to")],
        ),
        7 => ("Sequential", Some(0x1c), &[]),
        8 => ("IntSelector", Some(0x18), &[Int("Value")]),
        9 => ("Simultaneous", Some(0x8), &[]),
        10 => ("Event", None, &[]),
        11 => ("MaterialAnimation", Some(0x18), &[]),
        12 => ("FrameController", None, &[]),
        13 => ("DummyAnimation", Some(0x14), &[]),
        14 => ("RandomSelector", Some(0x1c), &[F32("Weight")]),
        16 => ("PreviousTagSelector", Some(0x8), &[Tag]),
        17 => (
            "BonePositionSelector",
            Some(0x24),
            &[F32("from"), F32("to")],
        ),
        18 => ("BoneVisibilityAnimation", Some(0x24), &[]),
        19 => ("InitialFrame", None, &[]),
        20 => ("BoneBlender", Some(0x18), &[]),
        21 => ("BoolSelector", Some(0x18), &[]),
        22 => ("Alert", None, &[]),
        23 => ("SubtractAnimation", Some(0x4), &[]),
        _ => return None,
    })
}

#[derive(Clone, Copy)]
pub enum Field {
    F32(&'static str),
    Int(&'static str),
    Text(&'static str),
    Tag,
}

struct File<'a> {
    pool: Pool<'a>,
    count: usize,
}

impl File<'_> {
    /// Zwei Werte: Steht im ersten was drin, kommt der echte Wert erst im Spiel aus einer Variable.
    fn pair(&self, at: usize, field: Field) -> Result<Node> {
        let (source, value) = (self.pool.r.u32(at)?, self.pool.r.u32(at + 4)?);
        if source != 0 {
            return Ok(Node::name(format!("from variable ({source:#x})")));
        }
        Ok(match field {
            Field::F32(_) => Node::f32(at + 4, value),
            Field::Text(_) => Node::text(at + 4, self.pool.text(value)?),
            _ => Node::s32(at + 4, value),
        })
    }

    fn target(&self, at: usize) -> Result<Node> {
        let target = self.pool.r.offset(at)?;
        if target == u32::MAX as usize {
            return Ok(Node::name("-"));
        }
        if target >= self.count {
            return invalid(format!("Node {target} does not exist"));
        }
        Ok(Node::name(format!("#{target}")))
    }

    fn node(&self, at: usize, number: usize) -> Result<Node> {
        let r = &self.pool.r;
        let kind = r.u16(at)?;
        let body = r.offset(at + 8)?;
        let mut out = Fields::default();
        out.add("Number", Node::fixed(number));
        let Some((name, links, fields)) = layout(kind) else {
            out.add("Type", Node::name(format!("Type {kind}")));
            return Ok(out.done());
        };
        out.add("Type", Node::name(name));
        let text = Field::Text("");
        match kind {
            3 => out.add("Animation", self.pair(body, text)?),
            11 => out.add("Animation", self.pair(body + 4, text)?),
            17 => {
                out.add("Bone 1", self.pair(body, text)?);
                out.add("Bone 2", self.pair(body + 8, text)?);
            }
            18 | 20 => out.add("Bone", self.pair(body, text)?),
            22 => out.add("Message", self.pair(body, text)?),
            _ => {}
        }
        if let Some(mut links) = links {
            // den gibt es kurz und lang, zu erkennen nur daran, wo die liste wirklich liegt
            if kind == 20 && !self.is_list(body + links)? {
                links += 8;
            }
            self.links(body + links, kind, fields, &mut out)?;
        }
        Ok(out.done())
    }

    fn is_list(&self, at: usize) -> Result<bool> {
        let r = &self.pool.r;
        let mut total = 0;
        for group in 0..4 {
            total += usize::from(r.u8(at + group * 2)?);
        }
        Ok(total > 0 && r.offset(at + 8)? == at + 8 + total * 4)
    }

    fn links(&self, at: usize, kind: u16, fields: &[Field], out: &mut Fields) -> Result<()> {
        let r = &self.pool.r;
        const GROUPS: [&str; 4] = ["Links", "Extra", "Events", "Control"];
        for (group, title) in GROUPS.iter().enumerate() {
            let count = usize::from(r.u8(at + group * 2)?);
            let first = usize::from(r.u8(at + group * 2 + 1)?);
            let mut list = Vec::new();
            for i in 0..count {
                let entry = r.offset(at + 8 + (first + i) * 4)?;
                if group != 0 || fields.is_empty() {
                    // hier steht vor dem ziel noch die nummer vom slot
                    let place = if group == 1 { 4 } else { 0 };
                    list.push(self.target(entry + place)?);
                    continue;
                }
                let mut case = Fields::default();
                let mut place = entry;
                // der letzte fall ist bei diesen arten immer „sonst“
                let is_default = matches!(kind, 1 | 2 | 8) && i + 1 == count;
                for field in fields {
                    match field {
                        Field::Tag => {
                            place += 4;
                            continue;
                        }
                        _ if is_default => {}
                        Field::F32(name) | Field::Int(name) | Field::Text(name) => {
                            case.add(*name, self.pair(place, *field)?);
                        }
                    }
                    place += 8;
                }
                if is_default {
                    case.add("Value", Node::name("otherwise"));
                }
                case.add("Nodes", self.target(place)?);
                list.push(case.done());
            }
            out.add(*title, Node::List(list));
        }
        Ok(())
    }
}

pub fn read(data: &[u8]) -> Result<Node> {
    let r = Reader::little(data);
    let version = r.u32(4)?;
    if version != 0x417 {
        return invalid(format!("ASB version {version:#x} is unknown"));
    }
    let (commands, count) = (r.offset(0xc)?, r.offset(0x10)?);
    let nodes = 0x6c + commands.saturating_mul(0x30);
    r.slice(nodes, count.saturating_mul(0x24))?;
    let pool = Pool {
        r,
        start: r.offset(0x24)?,
    };
    // neue texte kommen ans dateiende, also muss der textbereich auch wirklich der letzte sein
    for at in (0x20..0x50).step_by(4) {
        if r.offset(at)? > pool.start {
            return Err(Error::Invalid("The text area is not at the end".into()));
        }
    }
    let file = File { pool, count };
    let mut out = Fields::default();
    out.add("File", Node::name(file.pool.text(r.u32(8)?)?));
    out.add("Variables", variables(&file.pool, r.offset(0x20)?, 4)?);
    let mut starts = Fields::default();
    for i in 0..commands {
        let at = 0x6c + i * 0x30;
        starts.add(file.pool.text(r.u32(at)?)?, file.target(at + 0x2c)?);
    }
    out.add("Commands", starts.done());
    let all: Result<Vec<Node>> = (0..count).map(|i| file.node(nodes + i * 0x24, i)).collect();
    out.add("Nodes", Node::List(all?));
    Ok(out.done())
}
