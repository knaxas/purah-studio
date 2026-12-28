//! 3D-Modelle: Geometrie, Skelett und Bewegungen lesen, als glTF rausgeben und wieder reinholen
pub mod animation;
pub mod cave;
mod cave_edit;
pub mod clip;
pub mod collision;
mod depths;
pub mod figure;
pub mod gltf;
pub mod material;
pub mod math;
pub mod preview;
pub mod reduce;
pub mod render;
pub mod rig;
pub mod scene;
pub mod unpack;

mod files;
mod import;
mod more_bones;
mod roles;
mod shapes;
mod vertex;

pub use cave_edit::Changed;
pub use import::{Mesh, Report};
pub use shapes::{Bone, Lod, Material, Model, Shape};
pub use vertex::{Attribute, Format};

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Error(pub String);

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl From<formats::Error> for Error {
    fn from(e: formats::Error) -> Self {
        Self(e.to_string())
    }
}

pub(crate) fn fail<T>(message: impl Into<String>) -> Result<T> {
    Err(Error(message.into()))
}
