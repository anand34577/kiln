//! Read-only community catalogs and bounded downloads for the existing sandbox.

use std::{collections::HashSet, time::Duration};

use kiln_plugin::Plugin;
use reqwest::{Client, Url};
use serde::Deserialize;

const LIMIT: u64 = 256 * 1024;
const TIDY_RELEASE: &str = "https://raw.githubusercontent.com/anand34577/kiln/93a5320947193ba765c5261d1662ebb2462f5272/examples/plugins/tidy";

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Listing {
    pub id: String,
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub summary: String,
    pub source: String,
    manifest: String,
    module: String,
    digest: String,
}

#[derive(Deserialize)]
struct Catalog {
    schema: u32,
    plugins: Vec<Listing>,
}

pub(crate) fn starter_catalog() -> Vec<Listing> {
    vec![Listing {
        id: "tidy".into(),
        name: "Tidy".into(),
        version: "1.0.0".into(),
        publisher: "Kiln contributors".into(),
        summary: "Trim trailing whitespace and count build-output lines.".into(),
        source: "https://github.com/anand34577/kiln/tree/93a5320947193ba765c5261d1662ebb2462f5272/examples/plugins/tidy".into(),
        manifest: format!("{TIDY_RELEASE}/plugin.toml"),
        module: format!("{TIDY_RELEASE}/plugin.wasm"),
        digest: "bfd9f653a61f2248c580ed0cc3898c78ea32c6167cdb8ee67f674afd335a09c6".into(),
    }]
}

fn secure(url: &Url) -> bool {
    // Stricter than for updates: other people's code only comes from a public
    // address, never from this computer or its network.
    crate::updates::secure(url.as_str()).is_ok()
        && url.scheme() == "https"
        && url.domain().is_some_and(|domain| {
            domain.trim_end_matches('.').contains('.')
                && !domain.trim_end_matches('.').ends_with(".localhost")
        })
}

fn address(text: &str) -> Result<Url, String> {
    Url::parse(text.trim())
        .ok()
        .filter(secure)
        .ok_or_else(|| "Use an HTTPS hostname with no embedded credentials.".into())
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn client() -> Result<Client, String> {
    Client::builder()
        .user_agent("Kiln Plugin Manager")
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 || !secure(attempt.url()) {
                attempt.error("unsafe catalog redirect")
            } else {
                attempt.follow()
            }
        }))
        .build()
        .map_err(|error| error.to_string())
}

async fn bytes(client: &Client, url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let mut response = client
        .get(address(url)?)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| error.without_url().to_string())?;
    let too_big = || format!("The download exceeds its {limit} byte limit.");
    if response
        .content_length()
        .is_some_and(|length| length > limit)
    {
        return Err(too_big());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| error.without_url().to_string())?
    {
        if bytes.len() as u64 + chunk.len() as u64 > limit {
            return Err(too_big());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn parse_catalog(bytes: &[u8]) -> Result<Vec<Listing>, String> {
    let catalog: Catalog = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    if catalog.schema != 1 || catalog.plugins.len() > 200 {
        return Err("Use a version 1 catalog with at most 200 plugins.".into());
    }
    let mut ids = HashSet::new();
    for plugin in &catalog.plugins {
        if !valid_id(&plugin.id)
            || !ids.insert(plugin.id.to_ascii_lowercase())
            || plugin.name.trim().is_empty()
            || plugin.name.len() > 100
            || plugin.version.trim().is_empty()
            || plugin.version.len() > 48
            || plugin.publisher.trim().is_empty()
            || plugin.publisher.len() > 100
            || plugin.summary.len() > 512
            || plugin.digest.len() != 64
            || !plugin.digest.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(format!("Invalid catalog entry for {}.", plugin.name));
        }
        address(&plugin.manifest)?;
        address(&plugin.module)?;
        address(&plugin.source)?;
    }
    Ok(catalog.plugins)
}

pub(crate) async fn fetch(url: &str) -> Result<Vec<Listing>, String> {
    parse_catalog(&bytes(&client()?, url, LIMIT).await?)
}

impl Listing {
    pub(crate) fn host(&self) -> String {
        address(&self.manifest)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_default()
    }

    pub(crate) async fn download(&self) -> Result<Plugin, String> {
        let client = client()?;
        let (manifest, module) = tokio::try_join!(
            bytes(&client, &self.manifest, kiln_plugin::MAX_MANIFEST),
            bytes(&client, &self.module, kiln_plugin::MAX_MODULE),
        )?;
        self.validate_files(manifest, module)
    }

    fn validate_files(&self, manifest: Vec<u8>, module: Vec<u8>) -> Result<Plugin, String> {
        let plugin = Plugin::from_files(manifest, module).map_err(|error| error.to_string())?;
        if plugin.manifest.id != self.id
            || plugin.manifest.name != self.name
            || plugin.manifest.version != self.version
            || !plugin.digest.eq_ignore_ascii_case(&self.digest)
        {
            return Err("The downloaded plugin does not match the catalog entry.".into());
        }
        Ok(plugin)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn shipped_files() -> (Vec<u8>, Vec<u8>) {
        let manifest =
            String::from_utf8_lossy(include_bytes!("../../../examples/plugins/tidy/plugin.toml"))
                .replace("\r\n", "\n");
        let module = include_bytes!("../../../examples/plugins/tidy/plugin.wasm").to_vec();
        (manifest.into_bytes(), module)
    }

    fn validated_starter() -> (Listing, Plugin) {
        let entry = starter_catalog().remove(0);
        let (manifest, module) = shipped_files();
        let plugin = entry
            .validate_files(manifest, module)
            .expect("the pinned starter files");
        (entry, plugin)
    }

    fn catalog_bytes(entries: &[Listing]) -> Vec<u8> {
        let plugins: Vec<_> = entries
            .iter()
            .map(|entry| {
                serde_json::json!({
                    "id": entry.id.clone(),
                    "name": entry.name.clone(),
                    "version": entry.version.clone(),
                    "publisher": entry.publisher.clone(),
                    "summary": entry.summary.clone(),
                    "source": entry.source.clone(),
                    "manifest": entry.manifest.clone(),
                    "module": entry.module.clone(),
                    "digest": entry.digest.clone(),
                })
            })
            .collect();
        serde_json::to_vec(&serde_json::json!({"schema": 1, "plugins": plugins})).unwrap()
    }

    #[test]
    fn starter_catalog_matches_the_shipped_wasm() {
        let (entry, plugin) = validated_starter();
        let directory = tempfile::tempdir().unwrap();
        plugin.install_new(directory.path()).unwrap();
        assert!(plugin.install_new(directory.path()).is_err());
        assert_eq!(
            Plugin::load(&directory.path().join("tidy")).unwrap().digest,
            plugin.digest
        );

        let (manifest, module) = shipped_files();
        for change in ["digest", "name", "version"] {
            let mut changed = entry.clone();
            match change {
                "digest" => changed.digest = "0".repeat(64),
                "name" => changed.name = "Someone else's Tidy".into(),
                "version" => changed.version = "2.0.0".into(),
                _ => unreachable!(),
            }
            assert!(
                changed
                    .validate_files(manifest.clone(), module.clone())
                    .is_err(),
                "{change} mismatch was accepted"
            );
        }
    }

    #[test]
    fn custom_catalogs_load_and_reject_duplicate_or_unsafe_ids() {
        let (entry, _) = validated_starter();
        let loaded = parse_catalog(&catalog_bytes(std::slice::from_ref(&entry))).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].id, "tidy");

        let mut duplicate = entry.clone();
        duplicate.name = "Another listing".into();
        assert!(parse_catalog(&catalog_bytes(&[entry.clone(), duplicate])).is_err());
        let mut case_duplicate = entry.clone();
        case_duplicate.id = "TIDY".into();
        assert!(parse_catalog(&catalog_bytes(&[entry.clone(), case_duplicate])).is_err());

        let mut unsafe_id = entry;
        unsafe_id.id = "../tidy".into();
        assert!(parse_catalog(&catalog_bytes(&[unsafe_id])).is_err());
    }

    #[test]
    fn a_failed_new_install_preserves_the_existing_files() {
        let (_, plugin) = validated_starter();
        let directory = tempfile::tempdir().unwrap();
        plugin.install_new(directory.path()).unwrap();
        let place = directory.path().join("tidy");
        let manifest = place.join("plugin.toml");
        let module = place.join("plugin.wasm");
        let before = (fs::read(&manifest).unwrap(), fs::read(&module).unwrap());

        let (manifest_bytes, module_bytes) = shipped_files();
        let changed_manifest = String::from_utf8(manifest_bytes)
            .unwrap()
            .replace("version = \"1.0.0\"", "version = \"2.0.0\"");
        let changed = Plugin::from_files(changed_manifest.into_bytes(), module_bytes).unwrap();
        assert!(changed.install_new(directory.path()).is_err());
        assert_eq!(
            before,
            (fs::read(manifest).unwrap(), fs::read(module).unwrap())
        );
    }

    #[test]
    fn catalogs_refuse_insecure_download_addresses() {
        assert!(address("http://example.com/catalog.json").is_err());
        assert!(address("https://user:secret@example.com/catalog.json").is_err());
        assert!(address("https://127.0.0.1/catalog.json").is_err());
        assert!(parse_catalog(br#"{"schema":0,"plugins":[]}"#).is_err());
    }

    #[tokio::test]
    #[ignore = "fetches the pinned sample from GitHub"]
    async fn pinned_tidy_downloads_from_the_starter_catalog() {
        let entry = starter_catalog().remove(0);
        let plugin = entry.download().await.unwrap();
        let directory = tempfile::tempdir().unwrap();
        plugin.install_new(directory.path()).unwrap();
        assert_eq!(
            plugin.run("trim", "void setup() {}   \n").unwrap(),
            "void setup() {}\n"
        );
    }
}
