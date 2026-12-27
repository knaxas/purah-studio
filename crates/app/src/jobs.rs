use std::{
    sync::mpsc::{Receiver, TryRecvError, channel},
    thread,
};

use eframe::egui::Context;
use toolchain::Control;

pub struct Crashed;

/// Arbeit im Hintergrund. Wird der Job weggeworfen, bricht er ab.
pub struct Job<T> {
    results: Receiver<T>,
    pub control: Control,
}

impl<T: Send + 'static> Job<T> {
    pub fn start(ctx: &Context, work: impl FnOnce(&Control) -> T + Send + 'static) -> Self {
        let (sender, results) = channel();
        let control = Control::default();
        let (ctx, inner) = (ctx.clone(), control.clone());
        thread::spawn(move || {
            struct Wake(Context);
            impl Drop for Wake {
                fn drop(&mut self) {
                    self.0.request_repaint();
                }
            }
            // auch bei nem panic muss die oberfläche nochmal aufwachen
            let _wake = Wake(ctx);
            let sender = sender;
            let _ = sender.send(work(&inner));
        });
        Self { results, control }
    }

    pub fn poll(&self) -> Option<Result<T, Crashed>> {
        match self.results.try_recv() {
            Ok(value) => Some(Ok(value)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(Crashed)),
        }
    }
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.control.cancel();
    }
}
