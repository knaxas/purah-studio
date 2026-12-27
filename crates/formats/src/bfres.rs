use crate::{
    Error, Result,
    bytes::Reader,
    invalid,
    tree::{Fields, Node},
};

/// Wo im Kopf Zeiger auf Inhalt und Namensverzeichnis stehen
const GROUPS: [(&str, usize); 7] = [
    ("Models", 0x28),
    ("Bone animations", 0x58),
    ("Material animations", 0x68),
    ("Visibility animations", 0x78),
    ("Shape animations", 0x88),
    ("Scene animations", 0x98),
    ("Embedded files", 0xb8),
];

fn names(r: &Reader<'_>, at: usize) -> Result<Vec<String>> {
    if r.slice(at, 4)? != b"_DIC" && r.u32(at)? != 0 {
        return invalid(format!("The name directory is missing at byte {at:#x}"));
    }
    let count = r.offset(at + 4)?;
    r.slice(at, count.saturating_mul(16))?;
    (1..=count)
        .map(|i| {
            let at =
                usize::try_from(r.u64(at + 8 + i * 16 + 8)?).map_err(|_| Error::Truncated(at))?;
            let len = usize::from(r.u16(at)?);
            Ok(String::from_utf8_lossy(r.slice(at + 2, len)?).into_owned())
        })
        .collect()
}

/// Nur eine Übersicht, was drinsteckt. Bearbeiten kann man das hier nicht.
pub fn read(data: &[u8]) -> Result<Node> {
    let r = Reader::little(data);
    let mut out = Fields::default();
    let version = r.u32(8)?;
    out.add("Version", Node::name(format!("{version:#010x}")));
    for (title, at) in GROUPS {
        let dictionary = usize::try_from(r.u64(at + 8)?).map_err(|_| Error::Truncated(at))?;
        if dictionary != 0 {
            let names = names(&r, dictionary)?;
            out.add(
                title,
                Node::List(names.into_iter().map(Node::name).collect()),
            );
        }
    }
    Ok(out.done())
}
