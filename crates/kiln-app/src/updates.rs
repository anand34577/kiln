//! Release notifications and user-initiated downloads.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};

use egui::{RichText, Ui};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::{
    app::{AppMessage, KilnApp},
    components::{app_palette, field, text_button, ButtonKind},
    panels::hint,
    theme::{SPACE_MD, SPACE_SM, SPACE_XS, TEXT_BODY, TEXT_SMALL},
    views::caption,
};

const MAX_FEED: usize = 256 * 1024;
const MAX_DOWNLOAD: u64 = 1024 * 1024 * 1024;
const OFFICIAL_FEED: &str =
    "https://github.com/anand34577/kiln/releases/latest/download/latest.json";
const RELEASES: &str = "https://github.com/anand34577/kiln/releases";

/// The kind of computer, as release files are named after it.
const PLATFORM: &str = platform();

const fn platform() -> &'static str {
    if cfg!(all(windows, target_arch = "x86_64")) {
        "windows-x86_64"
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "macos-aarch64"
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        "macos-x86_64"
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "linux-x86_64"
    } else {
        "other"
    }
}

#[derive(Clone, Debug, Deserialize)]
struct Feed {
    version: Version,
    #[serde(default)]
    notes: String,
    files: HashMap<String, File>,
}

#[derive(Clone, Debug, Deserialize)]
struct File {
    url: String,
    sha256: String,
    size: u64,
}

#[derive(Clone, Debug)]
pub(crate) struct Release {
    version: Version,
    notes: String,
    file: Option<File>,
}

#[derive(Clone, Debug, Default)]
pub(crate) enum Updates {
    #[default]
    Unknown,
    Checking,
    Newest,
    Available(Release),
    Downloading(Version),
    Saved(Version, PathBuf),
    Failed(String),
}

/// Encrypted, except to this computer itself.
pub(crate) fn secure(url: &str) -> Result<reqwest::Url, String> {
    let url = reqwest::Url::parse(url.trim()).map_err(|error| format!("{url}: {error}"))?;
    let local = matches!(url.host_str(), Some("127.0.0.1" | "localhost"));
    let named = url.username().is_empty() && url.password().is_none();
    if named && (url.scheme() == "https" || (url.scheme() == "http" && local)) {
        Ok(url)
    } else {
        Err("Updates are only fetched over https.".into())
    }
}

pub(crate) fn client() -> Result<reqwest::Client, String> {
    let follow = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() > 5 || secure(attempt.url().as_str()).is_err() {
            attempt.error("an unsafe redirect")
        } else {
            attempt.follow()
        }
    });
    reqwest::Client::builder()
        .redirect(follow)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .user_agent("kiln")
        .build()
        .map_err(|error| error.to_string())
}

pub(crate) async fn get(url: &str) -> Result<reqwest::Response, String> {
    let answer = client()?.get(secure(url)?).send().await;
    answer
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| format!("Could not fetch {url}: {}", error.without_url()))
}

async fn check(feed: &str, current: &Version) -> Result<Option<Release>, String> {
    let mut answer = get(feed).await?;
    let mut text = Vec::new();
    while let Some(part) = answer.chunk().await.map_err(|error| error.to_string())? {
        text.extend_from_slice(&part);
        if text.len() > MAX_FEED {
            return Err("The answer is too long to be a list of releases.".into());
        }
    }
    let mut feed: Feed = serde_json::from_slice(&text)
        .map_err(|error| format!("The answer is not a list of releases: {error}"))?;
    Ok((feed.version > *current).then(|| Release {
        file: feed.files.remove(PLATFORM),
        version: feed.version,
        notes: feed.notes,
    }))
}

/// Fetch a file into `folder` and keep it only if it is the announced one.
async fn download(file: &File, folder: &Path) -> Result<PathBuf, String> {
    let url = secure(&file.url)?;
    let name = url
        .path_segments()
        .and_then(|mut parts| parts.next_back())
        .filter(|name| {
            !name.is_empty()
                && !name.starts_with('.')
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        })
        .ok_or("The release file has no usable name.")?
        .to_owned();
    if file.size > MAX_DOWNLOAD {
        return Err("The release file is too large.".into());
    }
    let place = folder.join(&name);
    if place.exists() {
        return Err(format!("{} is already there.", place.display()));
    }
    let part = folder.join(format!("{name}.part"));
    let result = fetch(file, &part).await;
    let result = match result {
        Ok(()) => tokio::fs::rename(&part, &place)
            .await
            .map_err(|error| error.to_string()),
        Err(error) => Err(error),
    };
    if let Err(error) = result {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(error);
    }
    Ok(place)
}

async fn fetch(file: &File, part: &Path) -> Result<(), String> {
    let mut answer = get(&file.url).await?;
    let mut target = tokio::fs::File::create(part)
        .await
        .map_err(|error| format!("{}: {error}", part.display()))?;
    let (mut hash, mut size) = (Sha256::new(), 0);
    while let Some(bytes) = answer.chunk().await.map_err(|error| error.to_string())? {
        size += bytes.len() as u64;
        if size > file.size {
            break;
        }
        hash.update(&bytes);
        let written = target.write_all(&bytes).await;
        written.map_err(|error| error.to_string())?;
    }
    target.sync_all().await.map_err(|error| error.to_string())?;
    let digest: String = hash
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if size != file.size || !digest.eq_ignore_ascii_case(file.sha256.trim()) {
        return Err("The download is not the announced file, so it was thrown away.".into());
    }
    Ok(())
}

fn current() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Version::new(0, 0, 0))
}

impl KilnApp {
    /// Once at startup, unless automatic checks are disabled.
    pub(crate) fn check_updates_at_start(&mut self) {
        if self.settings.check_for_updates {
            self.check_for_updates();
        }
    }

    pub(crate) fn check_for_updates(&mut self) {
        if matches!(self.updates, Updates::Checking | Updates::Downloading(_)) {
            return;
        }
        self.updates = Updates::Checking;
        let feed = self.settings.update_feed.trim();
        let feed = if feed.is_empty() { OFFICIAL_FEED } else { feed }.to_owned();
        let sender = self.message_tx.clone();
        self.handle.spawn(async move {
            let state = match check(&feed, &current()).await {
                Ok(Some(release)) => Updates::Available(release),
                Ok(None) => Updates::Newest,
                Err(error) => Updates::Failed(error),
            };
            let _ = sender.send(AppMessage::Updates(state));
        });
    }

    pub(crate) fn updates_news(&mut self, state: Updates) {
        match &state {
            Updates::Available(release) => {
                self.status = format!("Kiln {} is available", release.version);
            }
            Updates::Failed(error) => tracing::info!(%error, "the update check failed"),
            _ => {}
        }
        self.updates = state;
    }

    pub(crate) fn update_notice(&mut self, ui: &mut Ui) {
        if matches!(self.updates, Updates::Available(_))
            && ui
                .link("Update available")
                .on_hover_text("Open update preferences")
                .clicked()
        {
            self.open_settings();
            self.settings_page = crate::dialogs::SettingsPage::Updates;
        }
    }

    fn download_update(&mut self, version: Version, file: File) {
        let downloads = directories::UserDirs::new()
            .and_then(|folders| folders.download_dir().map(Path::to_path_buf));
        let Some(folder) = downloads else {
            self.updates = Updates::Failed("There is no downloads folder.".into());
            return;
        };
        self.updates = Updates::Downloading(version.clone());
        let sender = self.message_tx.clone();
        self.handle.spawn(async move {
            let state = match download(&file, &folder).await {
                Ok(path) => Updates::Saved(version, path),
                Err(error) => Updates::Failed(error),
            };
            let _ = sender.send(AppMessage::Updates(state));
        });
    }

    pub(crate) fn update_settings(&mut self, ui: &mut Ui) {
        let colors = app_palette(ui);
        ui.label(
            RichText::new(format!("Kiln {}", current()))
                .size(TEXT_BODY)
                .color(colors.text),
        );
        ui.add_space(SPACE_MD);
        ui.checkbox(
            &mut self.settings.check_for_updates,
            "Check for updates on startup",
        );
        ui.add_space(SPACE_MD);
        caption(ui, "Custom release feed");
        let feed = &mut self.settings.update_feed;
        field(ui, feed, "Use the official GitHub releases", f32::INFINITY);
        ui.add_space(SPACE_XS);
        ui.hyperlink_to("View GitHub releases", RELEASES);
        ui.add_space(SPACE_SM);
        let mut fetch = None;
        let state = self.updates.clone();
        let working = matches!(state, Updates::Checking | Updates::Downloading(_));
        if text_button(ui, "Check now", ButtonKind::Secondary, !working).clicked() {
            self.check_for_updates();
        }
        ui.add_space(SPACE_SM);
        match state {
            Updates::Unknown => {}
            Updates::Checking => hint(ui, "Checking…"),
            Updates::Newest => hint(ui, "This is the newest version."),
            Updates::Downloading(version) => hint(ui, &format!("Downloading {version}…")),
            Updates::Failed(error) => {
                ui.label(RichText::new(error).size(TEXT_SMALL).color(colors.error));
            }
            Updates::Available(release) => {
                ui.label(
                    RichText::new(format!("Version {} is available.", release.version))
                        .color(colors.text),
                );
                if !release.notes.is_empty() {
                    let notes: String = release.notes.chars().take(2_000).collect();
                    hint(ui, &notes);
                }
                ui.add_space(SPACE_SM);
                match release.file {
                    Some(file) => {
                        let host = secure(&file.url).ok();
                        let host = host.as_ref().and_then(|url| url.host_str());
                        let size = file.size as f64 / 1_048_576.0;
                        hint(
                            ui,
                            &format!("{size:.1} MB from {}", host.unwrap_or("an unsafe address")),
                        );
                        ui.add_space(SPACE_XS);
                        let name = "Save to Downloads";
                        if text_button(ui, name, ButtonKind::Primary, host.is_some()).clicked() {
                            fetch = Some((release.version, file));
                        }
                    }
                    None => hint(ui, "It has no file for this kind of computer."),
                }
            }
            Updates::Saved(version, path) => {
                hint(
                    ui,
                    &format!(
                        "Version {version} was saved and its checksum is right. Close Kiln and open it to update."
                    ),
                );
                ui.add_space(SPACE_XS);
                if text_button(ui, "Show in folder", ButtonKind::Secondary, true).clicked() {
                    if let Err(error) = crate::views::reveal(&path) {
                        self.updates = Updates::Failed(error.to_string());
                    }
                }
            }
        }
        if let Some((version, file)) = fetch {
            self.download_update(version, file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{io::AsyncReadExt, net::TcpListener};

    /// Answers every request with the same bytes.
    async fn serve(body: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let _ = stream.read(&mut [0; 4096]).await;
                let head = format!(
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(&body).await;
                let _ = stream.shutdown().await;
            }
        });
        address
    }

    #[tokio::test]
    async fn only_a_newer_version_is_offered() {
        let feed = format!(
            r#"{{"version":"0.10.0","files":{{"{PLATFORM}":{{"url":"https://x/k.exe","sha256":"00","size":1}}}}}}"#
        );
        let address = serve(feed.into_bytes()).await;
        let newer = check(&address, &Version::new(0, 9, 0)).await.unwrap();
        assert!(newer.unwrap().file.is_some());
        assert!(check(&address, &Version::new(0, 10, 0))
            .await
            .unwrap()
            .is_none());
        assert!(check("http://example.com/a", &current()).await.is_err());
        let nonsense = serve(b"<html>".to_vec()).await;
        assert!(check(&nonsense, &current()).await.is_err());
    }

    #[tokio::test]
    async fn a_download_must_match_its_checksum() {
        let folder = tempfile::tempdir().unwrap();
        let address = serve(b"kiln".to_vec()).await;
        let digest: String = Sha256::digest(b"kiln")
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let mut file = File {
            url: format!("{address}/kiln-setup.exe"),
            sha256: digest,
            size: 4,
        };
        let saved = download(&file, folder.path()).await.unwrap();
        assert_eq!(std::fs::read(&saved).unwrap(), b"kiln");
        // Never over a file that is there.
        assert!(download(&file, folder.path()).await.is_err());
        std::fs::remove_file(saved).unwrap();
        file.sha256 = "00".repeat(32);
        assert!(download(&file, folder.path()).await.is_err());
        file.size = 3;
        assert!(download(&file, folder.path()).await.is_err());
        file.url = format!("{address}/..%5Cx.exe");
        assert!(download(&file, folder.path()).await.is_err());
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    }
}
