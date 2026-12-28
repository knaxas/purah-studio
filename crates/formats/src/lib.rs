pub mod aamp;
pub mod byml;
pub mod edit;
pub mod gamedata;
pub mod graph;
pub mod havok;
pub mod havok_edit;
pub mod links;
pub mod mcpk;
pub mod merge;
pub mod msbt;
pub mod restbl;
pub mod sarc;
pub mod save;
pub mod scene;
pub mod tags;
pub mod terrain;
pub mod text;
pub mod tree;
mod volume;
pub mod world;
pub mod xlink;
pub mod zs;

mod ainb;
mod ainb_edit;
mod asb;
mod asb_edit;
mod baev;
mod bfres;
pub mod bytes;
mod cai;
mod effect;
mod evfl;
mod evfl_edit;
mod extra;
mod fcpx;
mod flyt;
mod moving;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("The file ends too early (at byte {0:#x})")]
    Truncated(usize),
    #[error("This is not a {0} file")]
    WrongMagic(&'static str),
    #[error("{0}")]
    Invalid(String),
    #[error("Line {line}: {message}")]
    Text { line: usize, message: String },
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

pub(crate) fn invalid<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::Invalid(message.into()))
}
