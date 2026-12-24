//! One-click clangd: find the official release, download it over https, check
//! it against the digest the release publishes, unpack the one binary and
//! point the language server at it. The archive is read in memory and only
//! the clangd binary is written, to a folder of Kiln's own choosing.

use std::path::PathBuf;

use sha2::{Digest, Sha256};

use crate::{app::AppMessage, updates::get};

const RELEASES: &str = "https://api.github.com/repos/clangd/clangd/releases/latest";
/// A larger clangd archive than this is not a clangd archive.
const MAX_ARCHIVE: u64 = 256 * 1024 * 1024;

/// The archive the current kind of computer needs, as the releases name them.
fn platform() -> Option<&'static str> {
    if cfg!(windows) {
        Some("windows")
    } else if cfg!(target_os = "macos") {
        Some("mac")
    } else if cfg!(target_os = "linux") {
        Some("linux")
    } else {
        None
    }
}

/// How the setup is getting on, shown wherever it was started.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum State {
    #[default]
    Idle,
    Finding,
    Downloading {
        done: u64,
        total: u64,
    },
    Unpacking,
    Done {
        path: PathBuf,
        version: String,
    },
    Failed(String),
}

impl State {
    pub fn busy(&self) -> bool {
        !matches!(self, Self::Idle | Self::Done { .. } | Self::Failed(_))
    }
}

#[derive(Default)]
pub(crate) struct Clangd {
    pub state: State,
}

struct Asset {
    url: String,
    size: u64,
    sha256: Option<String>,
    version: String,
}

/// The folder shared tools live in, beside the bundled Arduino toolchain.
fn tool_dir() -> Option<PathBuf> {
    std::env::var_os("KILN_STARTER_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            directories::ProjectDirs::from("studio", "kiln", "kiln")
                .map(|dirs| dirs.data_local_dir().to_owned())
        })
        .map(|dir| dir.join("clangd-v1"))
}

/// The newest clangd release's archive for this computer, as GitHub describes
/// it, with the digest the same answer publishes for that exact file.
async fn latest_asset() -> Result<Asset, String> {
    let Some(platform) = platform() else {
        return Err("clangd publishes no archive for this kind of computer.".into());
    };
    let answer = get(RELEASES).await?;
    let text = answer
        .text()
        .await
        .map_err(|error| format!("The release list cannot be read: {error}"))?;
    let value: serde_json::Value = serde_json::from_str(&text)
        .map_err(|error| format!("The release list is not JSON: {error}"))?;
    let tag = value["tag_name"]
        .as_str()
        .ok_or("The release names no version.")?
        .to_owned();
    let assets = value["assets"]
        .as_array()
        .ok_or("The release lists no files.")?;
    for asset in assets {
        let name = asset["name"].as_str().unwrap_or_default();
        let wanted = [
            format!("clangd-{platform}-{tag}.zip"),
            format!("clangd-{platform}.zip"),
        ];
        if !wanted.contains(&name.to_owned()) {
            continue;
        }
        return Ok(Asset {
            url: asset["browser_download_url"]
                .as_str()
                .ok_or("The archive has no address.")?
                .to_owned(),
            size: asset["size"].as_u64().ok_or("The release says no size.")?,
            sha256: asset["digest"]
                .as_str()
                .and_then(|digest| digest.strip_prefix("sha256:"))
                .map(str::to_owned),
            version: tag,
        });
    }
    Err(format!(
        "The clangd {tag} release has no archive for {platform}."
    ))
}

/// Download the archive into memory, reporting progress, and check it against
/// the published digest.
async fn download(asset: &Asset, progress: impl Fn(u64)) -> Result<Vec<u8>, String> {
    if asset.size > MAX_ARCHIVE {
        return Err("The clangd archive is implausibly large.".into());
    }
    let mut answer = get(&asset.url).await?;
    let (mut archive, mut seen) = (Vec::with_capacity(asset.size as usize), 0u64);
    while let Some(part) = answer
        .chunk()
        .await
        .map_err(|error| format!("The download stopped: {}", error.without_url()))?
    {
        seen += part.len() as u64;
        if seen > asset.size {
            return Err("The download is larger than the release announced.".into());
        }
        archive.extend_from_slice(&part);
        progress(seen);
    }
    let digest: String = Sha256::digest(&archive)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    match asset.sha256.as_deref() {
        Some(expected) if digest.eq_ignore_ascii_case(expected.trim()) => Ok(archive),
        Some(_) => {
            Err("The download is not the file the release announced, so it was thrown away.".into())
        }
        None => Err("This clangd release has no published checksum, so the download could not be checked and was thrown away. Install clangd yourself and set its path below.".into()),
    }
}

/// Unpack the one member that matters and write it where the language server
/// looks for shared tools.
fn install(archive: &[u8]) -> Result<PathBuf, String> {
    let members = crate::zip::members(archive)?;
    let name = format!("clangd{}", std::env::consts::EXE_SUFFIX);
    let member = crate::zip::find(&members, &name)
        .ok_or_else(|| "The archive holds no clangd binary.".to_owned())?;
    let binary = crate::zip::extract(archive, member)?;
    let dir = tool_dir().ok_or("The user data folder cannot be found.")?;
    std::fs::create_dir_all(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let path = dir.join(&name);
    kiln_core::atomic_write(&path, &binary).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
    }
    Ok(path)
}

/// The whole setup, reporting each phase through `report`.
async fn run(report: impl Fn(State) + Send + 'static) {
    let asset = match latest_asset().await {
        Ok(asset) => asset,
        Err(error) => return report(State::Failed(error)),
    };
    let total = asset.size;
    let telling = |done: u64| report(State::Downloading { done, total });
    let archive = match download(&asset, telling).await {
        Ok(archive) => archive,
        Err(error) => return report(State::Failed(error)),
    };
    report(State::Unpacking);
    let version = asset.version.clone();
    let installed = tokio::task::spawn_blocking(move || install(&archive))
        .await
        .map_err(|error| error.to_string())
        .and_then(|result| result);
    match installed {
        Ok(path) => report(State::Done { path, version }),
        Err(error) => report(State::Failed(error)),
    }
}

impl crate::app::KilnApp {
    /// Download and install clangd, unless that is already under way.
    pub(crate) fn start_clangd_setup(&mut self) {
        if self.clangd.state.busy() {
            return;
        }
        self.clangd.state = State::Finding;
        let sender = self.message_tx.clone();
        self.handle.spawn(async move {
            run(move |state| {
                let _ = sender.send(AppMessage::Clangd(state));
            })
            .await;
        });
    }

    pub(crate) fn clangd_news(&mut self, state: State) {
        let finished = matches!(state, State::Done { .. });
        self.clangd.state = state;
        if !finished {
            return;
        }
        if let State::Done { path, version } = self.clangd.state.clone() {
            self.settings.language_server = path.clone();
            if let Some(backup) = &mut self.settings_backup {
                backup.language_server = path.clone();
                if let Err(error) = self.settings_store.save(backup) {
                    tracing::warn!(%error, "could not save the installed clangd path");
                }
            } else {
                self.persist_preferences();
            }
            self.apply_tool_settings();
            self.status = format!("clangd {version} installed");
        }
    }

    /// The row of controls for the setup, wherever clangd is missing.
    pub(crate) fn clangd_setup_controls(&mut self, ui: &mut egui::Ui) {
        use crate::components::{text_button, ButtonKind};
        use crate::panels::hint;
        use crate::theme::TEXT_SMALL;
        let colors = crate::components::app_palette(ui);
        let state = self.clangd.state.clone();
        if state.busy() {
            match state {
                State::Finding => {
                    ui.add(egui::Spinner::new().size(13.0).color(colors.muted));
                    hint(ui, "Finding the newest clangd release…");
                }
                State::Downloading { done, total } => {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(13.0).color(colors.muted));
                        let megabytes = done as f32 / 1_048_576.0;
                        let of = total as f32 / 1_048_576.0;
                        hint(
                            ui,
                            &format!("Downloading clangd… {megabytes:.0} of {of:.0} MB"),
                        );
                    });
                    let fraction = if total > 0 {
                        done as f32 / total as f32
                    } else {
                        0.0
                    };
                    ui.add(
                        egui::ProgressBar::new(fraction)
                            .desired_height(5.0)
                            .fill(colors.accent),
                    );
                }
                State::Unpacking => {
                    ui.add(egui::Spinner::new().size(13.0).color(colors.muted));
                    hint(ui, "Unpacking…");
                }
                _ => {}
            }
            return;
        }
        match state {
            State::Failed(error) => {
                ui.label(egui::RichText::new(error).size(TEXT_SMALL).color(colors.error));
                ui.add_space(crate::theme::SPACE_XS);
                if text_button(ui, "Try again", ButtonKind::Secondary, true).clicked() {
                    self.start_clangd_setup();
                }
            }
            State::Done { version, .. } => {
                hint(ui, &format!("clangd {version} is installed and in use."));
            }
            _ => {
                if text_button(ui, "Install clangd", ButtonKind::Primary, true)
                    .on_hover_text(
                        "Download the official clangd binary from the clangd GitHub releases, check it against the published digest, and set it up. About 50 MB.",
                    )
                    .clicked()
                {
                    self.start_clangd_setup();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tool_folder_is_inside_the_user_data_area() {
        let dir = tool_dir().unwrap();
        assert!(dir.ends_with("clangd-v1"), "{}", dir.display());
    }

    #[tokio::test]
    async fn only_a_download_with_the_published_checksum_is_kept() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        for (sha256, kept) in [(Some(abc), true), (Some("00"), false), (None, false)] {
            let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/clangd.zip", server.local_addr().unwrap());
            tokio::spawn(async move {
                let (mut stream, _) = server.accept().await.unwrap();
                let mut seen = Vec::new();
                while !seen.ends_with(b"\r\n\r\n") {
                    assert!(stream.read_buf(&mut seen).await.unwrap() > 0);
                }
                let answer =
                    b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc";
                stream.write_all(answer).await.unwrap();
            });
            let asset = Asset {
                url,
                size: 3,
                sha256: sha256.map(str::to_owned),
                version: "1".into(),
            };
            assert_eq!(download(&asset, |_| {}).await.is_ok(), kept, "{sha256:?}");
        }
    }

    #[test]
    fn a_fake_archive_yields_no_binary() {
        let empty: &[u8] = &[];
        assert!(install(empty).is_err());
    }
}
