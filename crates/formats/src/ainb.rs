use crate::{
    Error, Result,
    bytes::Reader,
    invalid,
    tree::{Fields, Node},
};

pub const TYPES: [&str; 6] = ["int", "bool", "float", "string", "vec3", "ptr"];
pub const VALUE_SIZE: [usize; 6] = [12, 12, 12, 12, 20, 12];
pub const INPUT_SIZE: [usize; 6] = [16, 16, 16, 16, 24, 20];
pub const OUTPUT_SIZE: [usize; 6] = [4, 4, 4, 4, 4, 8];

pub struct Pool<'a> {
    pub r: Reader<'a>,
    pub start: usize,
}

impl Pool<'_> {
    pub fn text(&self, offset: u32) -> Result<String> {
        // die oberen bits sind schalter
        let at = self.start + (offset & 0x3f_ffff) as usize;
        self.r.c_str(at).map(str::to_owned)
    }

    pub fn vector(&self, at: usize) -> Result<Node> {
        let part = |i: usize| Ok(Node::f32(at + i * 4, self.r.u32(at + i * 4)?));
        Ok(Node::List(vec![part(0)?, part(1)?, part(2)?]))
    }
}

/// Variablen, von AINB und ASB fast gleich gespeichert
pub fn variables(pool: &Pool<'_>, at: usize, entry: usize) -> Result<Node> {
    let r = &pool.r;
    let mut out = Fields::default();
    let count = |t: usize| r.u16(at + t * 8).map(usize::from);
    let mut total = 0;
    for t in 0..6 {
        total += count(t)?;
    }
    let values = at + 48 + total * entry;
    for t in 0..6 {
        let first = usize::from(r.u16(at + t * 8 + 2)?);
        let offset = usize::from(r.u16(at + t * 8 + 4)?);
        for i in 0..count(t)? {
            let name = pool.text(r.u32(at + 48 + (first + i) * entry)?)?;
            let at = values + offset + i * if t == 4 { 12 } else { 4 };
            let value = match t {
                0 => Node::text(at, pool.text(r.u32(at)?)?),
                1 => Node::s32(at, r.u32(at)?),
                2 => Node::f32(at, r.u32(at)?),
                3 => Node::bool(at, r.u32(at)?, 1),
                4 => pool.vector(at)?,
                _ => Node::fixed("null"),
            };
            out.add(name, value);
        }
    }
    Ok(out.done())
}

pub fn node_type(id: u16) -> String {
    let name = match id {
        0 => "UserDefined",
        1 => "S32Selector",
        2 => "Sequential",
        3 => "Simultaneous",
        4 => "F32Selector",
        5 => "StringSelector",
        6 => "RandomSelector",
        7 => "BoolSelector",
        id => return format!("Type {id}"),
    };
    name.to_owned()
}

struct File<'a> {
    pool: Pool<'a>,
    nodes: usize,
    count: usize,
    values: [usize; 6],
    io: [usize; 12],
    multi: usize,
}

impl File<'_> {
    fn value(&self, t: usize, at: usize) -> Result<Node> {
        let word = self.pool.r.u32(at)?;
        Ok(match t {
            0 => Node::s32(at, word),
            1 => Node::bool(at, word, 1),
            2 => Node::f32(at, word),
            3 => Node::text(at, self.pool.text(word)?),
            4 => self.pool.vector(at)?,
            _ => Node::fixed("null"),
        })
    }

    /// `#3.Ergebnis`: Ausgang eines anderen Knotens
    fn source(&self, t: usize, node: i16, index: i16) -> Result<String> {
        let (Ok(node), Ok(index)) = (usize::try_from(node), usize::try_from(index)) else {
            return Ok("-".into());
        };
        if node >= self.count {
            return invalid(format!("Node {node} does not exist"));
        }
        let r = &self.pool.r;
        let parameters = r.offset(self.nodes + node * 0x3c + 0x14)?;
        let first = r.offset(parameters + 48 + t * 16 + 8)?;
        if index >= r.offset(parameters + 48 + t * 16 + 12)? {
            // gibts im spiel wirklich, zeigt auf nen ausgang, den der knoten nicht hat
            return Ok(format!("#{node}.Output {index}"));
        }
        let name = r.u32(self.io[t * 2 + 1] + (first + index) * OUTPUT_SIZE[t])?;
        Ok(format!("#{node}.{}", self.pool.text(name)?))
    }

    fn input(&self, t: usize, at: usize) -> Result<Node> {
        let r = &self.pool.r;
        let link = at + if t == 5 { 8 } else { 4 };
        let (node, index) = (r.u16(link)? as i16, r.u16(link + 2)? as i16);
        if node <= -100 {
            let first = usize::from((-100 - node) as u16);
            let mut out = Vec::new();
            for i in 0..usize::try_from(index).unwrap_or(0) {
                let at = self.multi + (first + i) * 8;
                let source = self.source(t, r.u16(at)? as i16, r.u16(at + 2)? as i16)?;
                out.push(Node::name(source));
            }
            return Ok(Node::List(out));
        }
        if node >= 0 {
            return Ok(Node::name(self.source(t, node, index)?));
        }
        self.value(t, link + 8)
    }

    fn node(&self, i: usize) -> Result<Node> {
        let r = &self.pool.r;
        let at = self.nodes + i * 0x3c;
        let mut out = Fields::default();
        out.add("Number", Node::fixed(i));
        out.add("Type", Node::name(node_type(r.u16(at)?)));
        let name = self.pool.text(r.u32(at + 8)?)?;
        if !name.is_empty() {
            out.add("Name", Node::name(name));
        }
        let parameters = r.offset(at + 0x14)?;
        let mut values = Fields::default();
        let mut inputs = Fields::default();
        let mut outputs = Vec::new();
        for t in 0..6 {
            let (first, count) = (
                r.offset(parameters + t * 8)?,
                r.offset(parameters + t * 8 + 4)?,
            );
            for k in first..first + self.limit(count)? {
                let at = self.values[t] + k * VALUE_SIZE[t];
                let name = self.pool.text(r.u32(at)?)?;
                let value = self.value(t, at + 8)?;
                let flags = r.u32(at + 4)?;
                if flags >> 31 != 0 {
                    // kommt zur laufzeit aus ner variable, der feste wert zählt dann nicht
                    let source = format!("{} {}", TYPES[t], flags & 0xffff);
                    let source = Node::name(format!("from variable ({source})"));
                    values.add(name, source);
                } else {
                    values.add(name, value);
                }
            }
            let io = parameters + 48 + t * 16;
            let (first, count) = (r.offset(io)?, r.offset(io + 4)?);
            for k in first..first + self.limit(count)? {
                let at = self.io[t * 2] + k * INPUT_SIZE[t];
                inputs.add(self.pool.text(r.u32(at)?)?, self.input(t, at)?);
            }
            let (first, count) = (r.offset(io + 8)?, r.offset(io + 12)?);
            for k in first..first + self.limit(count)? {
                let at = self.io[t * 2 + 1] + k * OUTPUT_SIZE[t];
                outputs.push(Node::name(self.pool.text(r.u32(at)?)?));
            }
        }
        out.add("Values", values.done());
        out.add("Inputs", inputs.done());
        out.add("Outputs", Node::List(outputs));

        let links = parameters + 48 + 96;
        let mut children = Fields::default();
        for kind in 0..10 {
            let count = usize::from(r.u8(links + kind * 2)?);
            let first = usize::from(r.u8(links + kind * 2 + 1)?);
            for k in first..first + count {
                let at = r.offset(links + 20 + k * 4)?;
                // nur diese beiden zeigen auf knoten, die mitlaufen
                if matches!(kind, 0 | 2) {
                    let target = r.u32(at)?;
                    let name = self.pool.text(r.u32(at + 4)?).unwrap_or_default();
                    let name = if name.is_empty() { "Next".into() } else { name };
                    children.add(name, Node::name(format!("#{target}")));
                }
            }
        }
        out.add("Links", children.done());
        Ok(out.done())
    }

    /// Eine kaputte Datei soll nicht für Milliarden Einträge Speicher holen.
    fn limit(&self, count: usize) -> Result<usize> {
        if count > self.pool.r.data.len() {
            return Err(Error::Truncated(self.pool.r.data.len()));
        }
        Ok(count)
    }
}

pub fn read(data: &[u8]) -> Result<Node> {
    let r = Reader::little(data);
    let version = r.u32(4)?;
    if version != 0x407 {
        return invalid(format!("AINB version {version:#x} is unknown"));
    }
    let pool = Pool {
        r,
        start: r.offset(0x24)?,
    };
    let (commands, count) = (r.offset(0xc)?, r.offset(0x10)?);
    let nodes = 0x74 + commands.saturating_mul(24);
    r.slice(nodes, count.saturating_mul(0x3c))?;
    let mut file = File {
        pool,
        nodes,
        count,
        values: [0; 6],
        io: [0; 12],
        multi: r.offset(0x38)?,
    };
    for (i, at) in file.values.iter_mut().enumerate() {
        *at = r.offset(r.offset(0x2c)? + i * 4)?;
    }
    for (i, at) in file.io.iter_mut().enumerate() {
        *at = r.offset(r.offset(0x34)? + i * 4)?;
    }
    let mut out = Fields::default();
    out.add("File", Node::name(file.pool.text(r.u32(8)?)?));
    out.add("Category", Node::name(file.pool.text(r.u32(0x60)?)?));
    out.add("Variables", variables(&file.pool, r.offset(0x20)?, 8)?);
    let mut starts = Fields::default();
    for i in 0..commands {
        let at = 0x74 + i * 24;
        let node = r.u16(at + 20)?;
        starts.add(file.pool.text(r.u32(at)?)?, Node::name(format!("#{node}")));
    }
    out.add("Commands", starts.done());
    let all: Result<Vec<Node>> = (0..count).map(|i| file.node(i)).collect();
    out.add("Nodes", Node::List(all?));
    Ok(out.done())
}
