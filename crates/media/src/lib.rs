//! Texturen und Ton: anschauen, rausholen, austauschen.
pub mod astc;
pub mod bars;
pub mod font;
pub mod ground;
pub mod image;
pub mod sky;
pub mod sound;
pub mod texture;
pub mod video;

mod adpcm;
mod bc7;
mod bntx;
mod opus;
mod tiling;
mod wav;

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct Error(pub String);

pub type Result<T> = std::result::Result<T, Error>;

fn fail<T>(message: impl Into<String>) -> Result<T> {
    Err(Error(message.into()))
}

fn slice(data: &[u8], at: usize, len: usize) -> Result<&[u8]> {
    at.checked_add(len)
        .and_then(|end| data.get(at..end))
        .ok_or_else(|| Error(format!("The file ends too early (at byte {at:#x})")))
}

fn u16_at(data: &[u8], at: usize) -> Result<u16> {
    let b = slice(data, at, 2)?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(data: &[u8], at: usize) -> Result<u32> {
    let b = slice(data, at, 4)?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn u64_at(data: &[u8], at: usize) -> Result<usize> {
    let (low, high) = (u32_at(data, at)?, u32_at(data, at + 4)?);
    if high != 0 {
        return fail(format!("Invalid address at byte {at:#x}"));
    }
    Ok(low as usize)
}

fn set_u16(data: &mut [u8], at: usize, v: u16) {
    data[at..at + 2].copy_from_slice(&v.to_le_bytes());
}

fn set_u32(data: &mut [u8], at: usize, v: u32) {
    data[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

/// Lässt alle Kerne mitarbeiten, die Reihenfolge bleibt trotzdem.
fn parallel<T: Send>(count: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
    let size = count.div_ceil(threads).max(1);
    std::thread::scope(|s| {
        let work = &work;
        let handles: Vec<_> = (0..count)
            .step_by(size)
            .map(|start| {
                let end = (start + size).min(count);
                s.spawn(move || (start..end).map(work).collect::<Vec<T>>())
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    })
}
