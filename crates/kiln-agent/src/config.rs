use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{keychain, AgentError, Result};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    #[serde(rename = "openai_compatible", alias = "open_ai_compatible")]
    OpenAiCompatible,
    Anthropic,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderConfig {
    pub id: String,
    pub name: Option<String>,
    pub kind: ProviderKind,
    pub base_url: String,
    pub model: String,
    pub supports_tools: bool,
    pub context_window: usize,
    pub api_key_env: Option<String>,
}

impl Default for ProviderConfig {
    fn default() -> Self {
        Self {
            id: "local".into(),
            name: Some("Local OpenAI-compatible server".into()),
            kind: ProviderKind::OpenAiCompatible,
            base_url: "http://localhost:11434/v1".into(),
            model: "qwen2.5-coder:14b".into(),
            supports_tools: true,
            context_window: 32_768,
            api_key_env: None,
        }
    }
}

impl ProviderConfig {
    pub fn validate(&self) -> Result<()> {
        if self.id.trim().is_empty() || self.model.trim().is_empty() {
            return Err(AgentError::Config(
                "provider id and model are required".into(),
            ));
        }
        if !self.base_url.starts_with("http://") && !self.base_url.starts_with("https://") {
            return Err(AgentError::Config(format!(
                "provider {} must use an http(s) base URL",
                self.id
            )));
        }
        if self.context_window == 0 {
            return Err(AgentError::Config("context_window must be positive".into()));
        }
        Ok(())
    }

    /// The key to send: the environment variable wins, then the keychain.
    /// Reading the keychain can block while the system asks for permission.
    pub fn api_key(&self) -> Option<String> {
        self.environment_key().or_else(|| keychain::read(self))
    }

    pub fn environment_key(&self) -> Option<String> {
        self.api_key_env
            .as_deref()
            .and_then(|name| std::env::var(name).ok())
            .filter(|key| !key.is_empty())
    }

    /// Whether a key sent here stays private on the way.
    pub fn is_private(&self) -> bool {
        let Some(rest) = self.base_url.strip_prefix("http://") else {
            return true;
        };
        let host = rest.split('/').next().unwrap_or_default();
        // A name before @ is not the host.
        !host.contains('@')
            && ["localhost", "127.0.0.1", "[::1]"]
                .iter()
                .any(|local| host == *local || host.starts_with(&format!("{local}:")))
    }

    pub fn display_name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.id)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentConfig {
    #[serde(rename = "provider")]
    pub providers: Vec<ProviderConfig>,
    pub default_provider: Option<String>,
}

impl AgentConfig {
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        match fs::read_to_string(path) {
            Ok(contents) => {
                let config: Self = toml::from_str(&contents)
                    .map_err(|error| AgentError::Config(error.to_string()))?;
                config.validate()?;
                Ok(config)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.into()),
        }
    }

    pub fn save(&self, path: impl AsRef<Path>) -> Result<()> {
        self.validate()?;
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let contents =
            toml::to_string_pretty(self).map_err(|error| AgentError::Config(error.to_string()))?;
        kiln_core::atomic_write(path, contents.as_bytes())?;
        Ok(())
    }

    /// Add a provider to the end of the file at `path`, leaving everything
    /// already in it, comments included, as it is.
    pub fn append(path: &Path, provider: &ProviderConfig) -> Result<Self> {
        #[derive(Serialize)]
        struct Entry<'a> {
            provider: [&'a ProviderConfig; 1],
        }
        let entry = Entry {
            provider: [provider],
        };
        let mut contents = match fs::read_to_string(path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error.into()),
        };
        if !contents.trim().is_empty() {
            contents = format!("{}\n\n", contents.trim_end());
        }
        contents.push_str(
            &toml::to_string(&entry).map_err(|error| AgentError::Config(error.to_string()))?,
        );
        let config: Self =
            toml::from_str(&contents).map_err(|error| AgentError::Config(error.to_string()))?;
        config.validate()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        kiln_core::atomic_write(path, contents.as_bytes())?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<()> {
        for (index, provider) in self.providers.iter().enumerate() {
            provider.validate()?;
            if self.providers[..index].iter().any(|p| p.id == provider.id) {
                return Err(AgentError::Config(format!(
                    "two providers are named `{}`",
                    provider.id
                )));
            }
        }
        if let Some(default) = &self.default_provider {
            if !self
                .providers
                .iter()
                .any(|provider| &provider.id == default)
            {
                return Err(AgentError::Config(format!(
                    "default provider `{default}` is not configured"
                )));
            }
        }
        Ok(())
    }

    /// The id of the provider a request with `id` would use: the given one,
    /// then the default, then the first configured.
    pub fn provider_id<'a>(&'a self, id: Option<&'a str>) -> Option<&'a str> {
        id.filter(|id| !id.is_empty())
            .or(self.default_provider.as_deref())
            .or_else(|| self.providers.first().map(|provider| provider.id.as_str()))
    }

    pub fn provider(&self, id: Option<&str>) -> Result<ProviderConfig> {
        let id = id
            .or(self.default_provider.as_deref())
            .or_else(|| self.providers.first().map(|provider| provider.id.as_str()))
            .ok_or_else(|| AgentError::Config("no AI provider is configured".into()))?;
        self.providers
            .iter()
            .find(|provider| provider.id == id)
            .cloned()
            .ok_or_else(|| AgentError::Config(format!("unknown provider `{id}`")))
    }

    pub fn example_toml() -> &'static str {
        "[[provider]]\nid = \"local-ollama\"\nname = \"Ollama\"\nkind = \"openai_compatible\"\nbase_url = \"http://localhost:11434/v1\"\nmodel = \"qwen2.5-coder:14b\"\nsupports_tools = true\ncontext_window = 32768\n\n# Claude, through the Anthropic API:\n# [[provider]]\n# id = \"claude\"\n# name = \"Claude\"\n# kind = \"anthropic\"\n# base_url = \"https://api.anthropic.com\"\n# model = \"claude-opus-5-5\"\n# context_window = 200000\n# api_key_env = \"ANTHROPIC_API_KEY\"\n\n# Keys come from the environment or the system keychain, never from this file.\n"
    }
}

pub fn default_config_path() -> Result<PathBuf> {
    let directories = directories::ProjectDirs::from("studio", "kiln", "kiln")
        .ok_or_else(|| AgentError::Config("cannot determine the config directory".into()))?;
    Ok(directories.config_dir().join("agents.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_config_has_no_secret() {
        let config: AgentConfig = toml::from_str(AgentConfig::example_toml()).unwrap();
        assert_eq!(config.providers.len(), 1);
        assert!(!AgentConfig::example_toml().contains("sk-"));
    }

    #[test]
    fn adding_a_provider_keeps_the_rest_of_the_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("agents.toml");
        fs::write(&path, AgentConfig::example_toml()).unwrap();
        let claude = ProviderConfig {
            id: "claude".into(),
            kind: ProviderKind::Anthropic,
            base_url: "https://api.anthropic.com".into(),
            ..Default::default()
        };
        let config = AgentConfig::append(&path, &claude).unwrap();
        assert_eq!(config.providers.len(), 2);
        let contents = fs::read_to_string(&path).unwrap();
        assert!(contents.starts_with(AgentConfig::example_toml().trim_end()));
        assert_eq!(AgentConfig::load(&path).unwrap().providers[1].id, "claude");
        assert!(AgentConfig::append(&path, &claude).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), contents);
    }

    #[test]
    fn the_provider_id_falls_back_to_the_default_and_the_first() {
        let mut config: AgentConfig = toml::from_str(AgentConfig::example_toml()).unwrap();
        assert_eq!(config.provider_id(None), Some("local-ollama"));
        assert_eq!(config.provider_id(Some("")), Some("local-ollama"));
        assert_eq!(config.provider_id(Some("other")), Some("other"));
        config.providers.clear();
        config.default_provider = None;
        assert_eq!(config.provider_id(None), None);
    }

    #[test]
    fn keys_are_only_private_over_https_or_on_this_computer() {
        for (url, private) in [
            ("https://api.example.com", true),
            ("http://localhost:11434/v1", true),
            ("http://127.0.0.1/v1", true),
            ("http://localhost.evil.com", false),
            ("http://localhost:1@evil.com", false),
            ("http://192.168.1.4:8080", false),
        ] {
            let provider = ProviderConfig {
                base_url: url.into(),
                ..Default::default()
            };
            assert_eq!(provider.is_private(), private, "{url}");
        }
    }
}
