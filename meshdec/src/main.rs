mod attributes;
mod bits;
mod codec;
mod groups;
mod index;
mod tables;
mod zstd;

use std::io::{Read, Write};

fn u32_at(data: &[u8], at: usize) -> usize {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize
}

fn model(data: &[u8]) -> Vec<u8> {
    let sizes = [u32_at(data, 0x10), u32_at(data, 0x14)];
    let aligns = [data[0x18].into(), data[0x19].into()];
    let codec = u16::from_le_bytes([data[0x1a], data[0x1b]]);
    let (mut out, vertices) = codec::decode(&data[0x22..], sizes, aligns, codec, &data[0x1c..]);
    out.resize(out.len().next_multiple_of(aligns[1].max(1)), 0);
    out.extend(vertices);
    out
}

fn chunk(data: &[u8]) -> Vec<u8> {
    let sizes = [u32_at(data, 8), u32_at(data, 4)];
    let codec = u16::from_le_bytes([data[0x14], data[0x15]]);
    let (indices, mut out) = codec::decode(&data[0x1c..], sizes, [2, 4], codec, &data[0x16..]);
    out.extend(indices);
    out
}

fn main() {
    std::panic::set_hook(Box::new(|info| {
        let text = info.payload_as_str().unwrap_or("the data is damaged");
        eprintln!("{text}");
    }));
    let mut data = Vec::new();
    std::io::stdin().read_to_end(&mut data).expect("no input");
    let out = std::panic::catch_unwind(|| {
        if data.starts_with(b"FMSH") {
            model(&data)
        } else {
            chunk(&data)
        }
    });
    match out {
        Ok(out) => std::io::stdout().write_all(&out).expect("no output"),
        Err(_) => std::process::exit(1),
    }
}
