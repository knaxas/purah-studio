mod analyze;
mod detect;
mod install;
mod process;
mod verify;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub use analyze::{Analysis, analyze};
pub use detect::{Detector, Found, State};
pub use install::{Offer, install, look_up};
pub use process::{Control, Output, Progress, hide_window, kill_tree, run, run_lines};
pub use verify::{build_lock, remove_subst, verify};

#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    #[error("Cancelled")]
    Cancelled,
    #[error("{0}")]
    Failed(String),
    #[error("{context}: {source}")]
    Io {
        context: String,
        source: std::io::Error,
    },
}

impl ToolError {
    pub fn io(context: impl Into<String>) -> impl FnOnce(std::io::Error) -> Self {
        let context = context.into();
        move |source| Self::Io { context, source }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolId {
    Devkitpro,
    Clangd,
    Jdk,
    Ghidra,
    Python,
    Git,
    Ryujinx,
    Eden,
}

impl ToolId {
    pub fn key(self) -> &'static str {
        match self {
            Self::Devkitpro => "devkitpro",
            Self::Clangd => "clangd",
            Self::Jdk => "jdk",
            Self::Ghidra => "ghidra",
            Self::Python => "python",
            Self::Git => "git",
            Self::Ryujinx => "ryujinx",
            Self::Eden => "eden",
        }
    }

    /// Bei diesen reicht ein Aufruf mit `--version` nicht als Beweis.
    pub fn needs_real_test(self) -> bool {
        matches!(self, Self::Devkitpro | Self::Ghidra)
    }

    pub fn is_folder(self) -> bool {
        matches!(self, Self::Devkitpro | Self::Jdk | Self::Ghidra)
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Source {
    Winget {
        package: String,
    },
    Github {
        repo: String,
        prefix: String,
        suffix: String,
    },
}

#[derive(Clone, Debug, Deserialize)]
pub struct Tool {
    pub id: ToolId,
    pub name: String,
    pub purpose: String,
    #[serde(default)]
    pub optional: bool,
    pub min_version: Option<String>,
    #[serde(default)]
    pub packages: Vec<String>,
    pub source: Option<Source>,
    pub hint: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ToolList {
    #[serde(rename = "tool")]
    pub tools: Vec<Tool>,
}

impl ToolList {
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    pub fn bundled() -> Self {
        Self::parse(include_str!("../../../data/tools.toml")).expect("data/tools.toml is invalid")
    }

    pub fn get(&self, id: ToolId) -> Option<&Tool> {
        self.tools.iter().find(|t| t.id == id)
    }
}

/// Ordner, in die der Editor selbst installieren darf
#[derive(Clone, Debug)]
pub struct Folders {
    pub data: PathBuf,
}

impl Folders {
    pub fn tools(&self) -> PathBuf {
        self.data.join("tools")
    }

    pub fn downloads(&self) -> PathBuf {
        self.data.join("downloads")
    }

    pub fn venv_python(&self) -> PathBuf {
        self.data.join("venv/Scripts/python.exe")
    }
}

fn version_at_least(version: &str, minimum: &str) -> bool {
    let parse = |v: &str| -> Vec<u32> {
        v.split(['.', '+', '-', '_'])
            .map_while(|p| p.parse().ok())
            .collect()
    };
    parse(version) >= parse(minimum)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert!(version_at_least("25.0.5.1+2", "25"));
        assert!(version_at_least("3.14.4", "3.10"));
        assert!(!version_at_least("3.9.1", "3.10"));
        assert!(!version_at_least("21.0.13", "25"));
    }

    #[test]
    fn jdk_is_installed_before_ghidra() {
        let list = ToolList::bundled();
        let at = |id| list.tools.iter().position(|t| t.id == id).unwrap();
        assert!(at(ToolId::Jdk) < at(ToolId::Ghidra));
    }
}
