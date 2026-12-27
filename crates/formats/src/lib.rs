pub mod aamp;
pub mod byml;
pub mod edit;
pub mod msbt;
pub mod restbl;
pub mod sarc;
pub mod text;
pub mod tree;
pub mod zs;

mod ainb;
mod asb;
mod baev;
mod bfres;
mod bytes;
mod evfl;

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
