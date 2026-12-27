use std::{
    ptr::null_mut,
    sync::{Mutex, PoisonError},
};

use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

/// Windows liest beim Abspielen direkt aus diesem Speicher, er muss also liegen bleiben.
static CURRENT: Mutex<Vec<u8>> = Mutex::new(Vec::new());

pub fn start(wav: Vec<u8>) -> Result<(), String> {
    let mut current = CURRENT.lock().unwrap_or_else(PoisonError::into_inner);
    halt();
    *current = wav;
    // SAFETY: Der Puffer lebt, bis er nach `halt` ausgetauscht wird.
    let ok = unsafe {
        PlaySoundW(
            current.as_ptr().cast(),
            null_mut(),
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        )
    };
    if ok == 0 {
        return Err("Windows could not play the sound".into());
    }
    Ok(())
}

pub fn stop() {
    let mut current = CURRENT.lock().unwrap_or_else(PoisonError::into_inner);
    halt();
    *current = Vec::new();
}

fn halt() {
    // SAFETY: Ohne Namen stoppt der Aufruf nur, was gerade läuft.
    unsafe { PlaySoundW(null_mut(), null_mut(), 0) };
}
