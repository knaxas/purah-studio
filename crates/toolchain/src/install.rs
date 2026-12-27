use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use serde_json::Value;
use sha2::{Digest, Sha256};
use ureq::{
    Agent,
    tls::{RootCerts, TlsConfig, TlsProvider},
};

use crate::{Control, Folders, Found, Source, State, Tool, ToolError, ToolId, process::run};

const HOUR: Duration = Duration::from_secs(3600);

#[derive(Clone, Debug)]
enum Action {
    Winget { package: String },
    Zip { file: String },
    Installer { file: String },
    Packages { python: PathBuf },
}

/// Alles, was der Benutzer vor dem Download sehen muss
#[derive(Clone, Debug)]
pub struct Offer {
    pub id: ToolId,
    pub name: String,
    pub version: String,
    pub url: String,
    pub size: Option<u64>,
    pub sha256: Option<String>,
    pub target: String,
    pub license: Option<String>,
    pub hint: Option<String>,
    action: Action,
    packages: Vec<String>,
}

pub fn look_up(
    tool: &Tool,
    found: &Found,
    folders: &Folders,
    control: &Control,
) -> Result<Offer, ToolError> {
    control.report(format!("{}: checking the source", tool.name), None);
    let packages_only = !tool.packages.is_empty() && matches!(found.state, State::Incomplete(_));
    if let (true, Some(python)) = (packages_only, &found.path) {
        return look_up_packages(tool, python, folders, control);
    }
    match &tool.source {
        Some(Source::Winget { package }) => look_up_winget(tool, package, control),
        Some(Source::Github {
            repo,
            prefix,
            suffix,
        }) => look_up_github(tool, repo, prefix, suffix, folders),
        None => Err(ToolError::Failed(format!(
            "The editor does not install {}. Please enter the path.",
            tool.name
        ))),
    }
}

pub fn install(offer: &Offer, folders: &Folders, control: &Control) -> Result<(), ToolError> {
    control.check()?;
    match &offer.action {
        Action::Winget { package } => {
            control.report(format!("Installing {} with winget", offer.name), None);
            let mut command = Command::new("winget");
            command.args([
                "install",
                "--id",
                package,
                "--exact",
                "--source",
                "winget",
                "--version",
                &offer.version,
                "--accept-source-agreements",
                "--accept-package-agreements",
                "--disable-interactivity",
            ]);
            expect_success(run(&mut command, control, HOUR)?, "winget")
        }
        Action::Zip { file } => {
            let archive = download(offer, file, folders, control)?;
            unpack(&archive, &folders.tools(), &offer.name, control)?;
            let _ = fs::remove_file(archive);
            Ok(())
        }
        Action::Installer { file } => {
            let installer = download(offer, file, folders, control)?;
            control.report(
                format!("{}: please continue in the installer", offer.name),
                None,
            );
            // der installer will adminrechte, die gibts nur über Start-Process
            let script = format!(
                "$ErrorActionPreference = 'Stop'; Start-Process -Wait -FilePath '{}'",
                installer.display().to_string().replace('\'', "''")
            );
            let mut command = Command::new("powershell");
            command.args(["-NoProfile", "-Command", &script]);
            expect_success(run(&mut command, control, HOUR * 6)?, "The installer")
        }
        Action::Packages { python } => {
            control.report("Creating the Python environment", None);
            let venv = folders.data.join("venv");
            let mut create = Command::new(python);
            create.args(["-I", "-m", "venv"]).arg(&venv);
            expect_success(run(&mut create, control, HOUR)?, "venv")?;
            control.report("Installing Python packages", None);
            let mut pip = Command::new(folders.venv_python());
            pip.args(["-I", "-m", "pip", "install", "--disable-pip-version-check"])
                .args(&offer.packages);
            expect_success(run(&mut pip, control, HOUR)?, "pip")
        }
    }
}

fn expect_success(output: crate::process::Output, name: &str) -> Result<(), ToolError> {
    if output.success {
        return Ok(());
    }
    Err(ToolError::Failed(format!(
        "{name} reports an error:\n{}",
        output.tail()
    )))
}

fn agent() -> Agent {
    Agent::config_builder()
        .https_only(true)
        .user_agent("purah-studio")
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into()
}

fn web_error(url: &str) -> impl FnOnce(ureq::Error) -> ToolError {
    move |e| ToolError::Failed(format!("{url} cannot be reached: {e}"))
}

fn remote_size(url: &str) -> Option<u64> {
    let response = agent().head(url).call().ok()?;
    let length = response.headers().get("content-length")?;
    length.to_str().ok()?.parse().ok()
}

fn look_up_winget(tool: &Tool, package: &str, control: &Control) -> Result<Offer, ToolError> {
    let mut command = Command::new("winget");
    command.args([
        "show",
        "--id",
        package,
        "--exact",
        "--source",
        "winget",
        "--accept-source-agreements",
        "--disable-interactivity",
    ]);
    let output = run(&mut command, control, Duration::from_secs(90))?;
    let info = parse_winget(&output.text).ok_or_else(|| {
        ToolError::Failed(format!(
            "winget has no information about {package}:\n{}",
            output.tail()
        ))
    })?;
    Ok(Offer {
        id: tool.id,
        name: tool.name.clone(),
        size: remote_size(&info.url),
        version: info.version,
        url: info.url,
        sha256: info.sha256,
        target: "winget default folder".into(),
        license: info.license,
        hint: tool.hint.clone(),
        action: Action::Winget {
            package: package.to_owned(),
        },
        packages: Vec::new(),
    })
}

struct WingetInfo {
    version: String,
    url: String,
    sha256: Option<String>,
    license: Option<String>,
}

fn parse_winget(text: &str) -> Option<WingetInfo> {
    let mut version = None;
    let mut url = None;
    let mut sha256 = None;
    let mut license = None;
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        // winget übersetzt die feldnamen, deswegen nur auf die stabilen teile schauen
        let (key, value) = (key.trim().to_lowercase(), value.trim());
        if key == "version" {
            version.get_or_insert(value);
        } else if key.contains("installer") && value.starts_with("https://") {
            url.get_or_insert(value);
        } else if key.contains("sha256") && value.len() == 64 {
            sha256.get_or_insert(value);
        } else if (key == "lizenz" || key == "license") && !value.is_empty() {
            license.get_or_insert(value);
        }
    }
    Some(WingetInfo {
        version: version?.to_owned(),
        url: url?.to_owned(),
        sha256: sha256.map(str::to_owned),
        license: license.map(str::to_owned),
    })
}

fn look_up_github(
    tool: &Tool,
    repo: &str,
    prefix: &str,
    suffix: &str,
    folders: &Folders,
) -> Result<Offer, ToolError> {
    let api = format!("https://api.github.com/repos/{repo}/releases/latest");
    let mut response = agent().get(&api).call().map_err(web_error(&api))?;
    let text = response
        .body_mut()
        .read_to_string()
        .map_err(web_error(&api))?;
    let release: Value = serde_json::from_str(&text)
        .map_err(|e| ToolError::Failed(format!("Unexpected answer from {api}: {e}")))?;
    let asset = pick_asset(&release, prefix, suffix)
        .ok_or_else(|| ToolError::Failed(format!("{repo} offers no matching file")))?;
    let url = asset["browser_download_url"].as_str().unwrap_or_default();
    if !url.starts_with(&format!("https://github.com/{repo}/")) {
        return Err(ToolError::Failed(format!(
            "Unexpected download address: {url}"
        )));
    }
    let file = asset["name"].as_str().unwrap_or_default().to_owned();
    let is_zip = suffix == ".zip";
    Ok(Offer {
        id: tool.id,
        name: tool.name.clone(),
        version: release["tag_name"].as_str().unwrap_or("?").to_owned(),
        url: url.to_owned(),
        size: asset["size"].as_u64(),
        sha256: asset["digest"]
            .as_str()
            .and_then(|d| d.strip_prefix("sha256:"))
            .map(str::to_owned),
        target: if is_zip {
            folders.tools().display().to_string()
        } else {
            "chosen in the installer".into()
        },
        license: None,
        hint: tool.hint.clone(),
        action: if is_zip {
            Action::Zip { file }
        } else {
            Action::Installer { file }
        },
        packages: Vec::new(),
    })
}

fn pick_asset<'a>(release: &'a Value, prefix: &str, suffix: &str) -> Option<&'a Value> {
    release["assets"].as_array()?.iter().find(|a| {
        a["name"].as_str().is_some_and(|n| {
            n.starts_with(prefix) && n.ends_with(suffix) && !n.contains(['/', '\\', ':'])
        })
    })
}

fn look_up_packages(
    tool: &Tool,
    python: &Path,
    folders: &Folders,
    control: &Control,
) -> Result<Offer, ToolError> {
    let dir = tempfile::tempdir().map_err(ToolError::io("Temp folder"))?;
    let report = dir.path().join("report.json");
    let mut command = Command::new(python);
    command
        .args([
            "-I",
            "-m",
            "pip",
            "install",
            "--dry-run",
            "--ignore-installed",
        ])
        .args(["--disable-pip-version-check", "--quiet", "--report"])
        .arg(&report)
        .args(&tool.packages);
    expect_success(run(&mut command, control, HOUR)?, "pip")?;
    let text = fs::read_to_string(&report).map_err(ToolError::io("pip report"))?;
    let json: Value = serde_json::from_str(&text)
        .map_err(|e| ToolError::Failed(format!("Unexpected pip report: {e}")))?;
    let mut packages = Vec::new();
    let mut size = Some(0);
    for item in json["install"].as_array().into_iter().flatten() {
        let meta = &item["metadata"];
        let name = meta["name"].as_str().unwrap_or_default();
        let version = meta["version"].as_str().unwrap_or_default();
        packages.push(format!("{name}=={version}"));
        let bytes = item["download_info"]["url"].as_str().and_then(remote_size);
        size = size.zip(bytes).map(|(a, b)| a + b);
    }
    Ok(Offer {
        id: tool.id,
        name: format!("{} packages", tool.name),
        version: packages.join(", "),
        url: "https://pypi.org".into(),
        size,
        sha256: None,
        target: folders.data.join("venv").display().to_string(),
        license: None,
        hint: None,
        action: Action::Packages {
            python: python.to_owned(),
        },
        packages,
    })
}

fn download(
    offer: &Offer,
    file: &str,
    folders: &Folders,
    control: &Control,
) -> Result<PathBuf, ToolError> {
    let dir = folders.downloads();
    fs::create_dir_all(&dir).map_err(ToolError::io(dir.display().to_string()))?;
    let mut response = agent()
        .get(&offer.url)
        .call()
        .map_err(web_error(&offer.url))?;
    let mut reader = response.body_mut().with_config().limit(u64::MAX).reader();
    let part = dir.join(format!("{file}.part"));
    let result = copy_checked(&mut reader, &part, offer, control);
    if let Err(e) = result {
        let _ = fs::remove_file(&part);
        return Err(e);
    }
    let target = dir.join(file);
    fs::rename(&part, &target).map_err(ToolError::io(target.display().to_string()))?;
    Ok(target)
}

fn copy_checked(
    reader: &mut impl Read,
    path: &Path,
    offer: &Offer,
    control: &Control,
) -> Result<(), ToolError> {
    let context = || path.display().to_string();
    let mut file = fs::File::create(path).map_err(ToolError::io(context()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 17];
    let mut done = 0u64;
    loop {
        control.check()?;
        let n = reader
            .read(&mut buffer)
            .map_err(ToolError::io("The download was interrupted"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buffer[..n])
            .map_err(ToolError::io(context()))?;
        hasher.update(&buffer[..n]);
        done += n as u64;
        let fraction = offer.size.map(|s| done as f32 / s.max(1) as f32);
        control.report(
            format!("Downloading {} ({} MB)", offer.name, done / 1_000_000),
            fraction,
        );
    }
    if offer.size.is_some_and(|s| s != done) {
        return Err(ToolError::Failed("The download is incomplete".into()));
    }
    let hash: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if let Some(expected) = &offer.sha256
        && !expected.eq_ignore_ascii_case(&hash)
    {
        return Err(ToolError::Failed(
            "The checksum does not match. The file was discarded.".into(),
        ));
    }
    file.sync_all().map_err(ToolError::io(context()))
}

fn unpack(archive: &Path, target: &Path, name: &str, control: &Control) -> Result<(), ToolError> {
    let zip_error =
        |e: zip::result::ZipError| ToolError::Failed(format!("The archive is damaged: {e}"));
    let io = |p: &Path| ToolError::io(p.display().to_string());
    fs::create_dir_all(target).map_err(io(target))?;
    let temp = tempfile::Builder::new()
        .prefix(".unfertig-")
        .tempdir_in(target)
        .map_err(io(target))?;
    let file = fs::File::open(archive).map_err(io(archive))?;
    let mut zip = zip::ZipArchive::new(io::BufReader::new(file)).map_err(zip_error)?;
    let count = zip.len();
    for i in 0..count {
        control.check()?;
        let mut entry = zip.by_index(i).map_err(zip_error)?;
        let Some(relative) = entry.enclosed_name() else {
            return Err(ToolError::Failed(format!(
                "The archive contains a forbidden path (entry {})",
                i
            )));
        };
        let path = temp.path().join(relative);
        if entry.is_dir() {
            fs::create_dir_all(&path).map_err(io(&path))?;
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(io(parent))?;
        }
        let mut out = fs::File::create(&path).map_err(io(&path))?;
        io::copy(&mut entry, &mut out).map_err(io(&path))?;
        control.report(
            format!("Unpacking {name}"),
            Some((i + 1) as f32 / count as f32),
        );
    }
    let entries = fs::read_dir(temp.path()).map_err(io(temp.path()))?;
    for entry in entries.flatten() {
        let goal = target.join(entry.file_name());
        if goal.exists() {
            return Err(ToolError::Failed(format!(
                "{} already exists and will not be overwritten.",
                goal.display()
            )));
        }
        fs::rename(entry.path(), &goal).map_err(io(&goal))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(data: &[u8], sha256: &str) -> Offer {
        Offer {
            id: ToolId::Ghidra,
            name: "Test".into(),
            version: "1".into(),
            url: String::new(),
            size: Some(data.len() as u64),
            sha256: Some(sha256.into()),
            target: String::new(),
            license: None,
            hint: None,
            action: Action::Zip { file: "x".into() },
            packages: Vec::new(),
        }
    }

    #[test]
    fn wrong_checksum_and_short_download_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x");
        let good = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let control = Control::default();
        let copy = |mut data: &[u8], o: &Offer| copy_checked(&mut data, &path, o, &control);
        assert!(copy(b"abc", &offer(b"abc", good)).is_ok());
        assert!(copy(b"abd", &offer(b"abd", good)).is_err());
        assert!(copy(b"ab", &offer(b"abc", good)).is_err());
        control.cancel();
        assert!(matches!(
            copy(b"abc", &offer(b"abc", good)),
            Err(ToolError::Cancelled)
        ));
    }

    #[test]
    fn unpacking_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("a.zip");
        let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
        zip.start_file("tool/run.bat", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"neu").unwrap();
        zip.finish().unwrap();
        let target = dir.path().join("Ziel ö");
        let control = Control::default();
        unpack(&archive, &target, "x", &control).unwrap();
        fs::write(target.join("tool/run.bat"), "meins").unwrap();
        assert!(unpack(&archive, &target, "x", &control).is_err());
        assert_eq!(fs::read(target.join("tool/run.bat")).unwrap(), b"meins");
        assert_eq!(fs::read_dir(&target).unwrap().count(), 1);
    }

    #[test]
    fn winget_output_is_read_in_german_and_english() {
        let hash = "a".repeat(64);
        let german = format!(
            "Gefunden X [Y]\nVersion: 25.0.5\nHerausgeber-URL: https://a.b\nLizenz: MIT\nInstallationsprogramm:\n  Installertyp: wix\n  Installer-URL: https://a.b/c.msi\n  Sha256-Installer: {hash}\n"
        );
        let english = format!(
            "Found X [Y]\nVersion: 25.0.5\nPublisher Url: https://a.b\nLicense: MIT\nInstaller:\n  Installer Type: wix\n  Installer Url: https://a.b/c.msi\n  Installer SHA256: {hash}\n"
        );
        for text in [german, english] {
            let info = parse_winget(&text).unwrap();
            assert_eq!(info.version, "25.0.5");
            assert_eq!(info.url, "https://a.b/c.msi");
            assert_eq!(info.sha256.as_deref(), Some(hash.as_str()));
            assert_eq!(info.license.as_deref(), Some("MIT"));
        }
    }
}
