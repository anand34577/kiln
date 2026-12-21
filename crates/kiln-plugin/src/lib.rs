//! Plugins: WebAssembly modules that turn text into text.
//!
//! A module runs in an interpreter and is given nothing to call: no files, no
//! network, no processes, no hardware. What it gets to read is named in its
//! manifest, and what it returns is only shown or reviewed by a person.

use std::{
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::Deserialize;
use sha2::{Digest, Sha256};
use wasmi::{Config, Engine, Linker, Module, Store, StoreLimits, StoreLimitsBuilder};

const MANIFEST: &str = "plugin.toml";
pub const MAX_MODULE: u64 = 16 * 1024 * 1024;
pub const MAX_MANIFEST: u64 = 64 * 1024;
const MAX_TEXT: usize = 16 * 1024 * 1024;
const MAX_MEMORY: usize = 128 * 1024 * 1024;
/// Enough for seconds of work, after which a plugin is stopped.
const FUEL: u64 = 2_000_000_000;

#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    #[error("{0}")]
    Invalid(String),
    #[error("{0} is too large")]
    TooLarge(String),
    #[error("the plugin did not finish in time")]
    OutOfTime,
    #[error("the plugin failed: {0}")]
    Failed(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, PluginError>;

/// What a command is given. It sees nothing else.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reads {
    #[default]
    Nothing,
    File,
    BuildOutput,
    Serial,
}

impl Reads {
    pub fn explain(self) -> &'static str {
        match self {
            Self::Nothing => "reads nothing",
            Self::File => "reads the file that is open",
            Self::BuildOutput => "reads the build output",
            Self::Serial => "reads the serial monitor",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Gives {
    /// Something to show.
    #[default]
    Text,
    /// A new version of the open file, to be reviewed.
    Edit,
}

impl Gives {
    pub fn explain(self) -> &'static str {
        match self {
            Self::Text => "shows a text",
            Self::Edit => "suggests changes to it",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub reads: Reads,
    #[serde(default)]
    pub gives: Gives,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_module")]
    pub module: String,
    pub commands: Vec<Command>,
}

fn default_module() -> String {
    "plugin.wasm".into()
}

/// A plugin as it was read. Later changes on disk do not affect it.
#[derive(Clone, Debug)]
pub struct Plugin {
    pub manifest: Manifest,
    /// Of the manifest and the module. Permission is given to this, so a
    /// changed plugin has to ask again.
    pub digest: String,
    text: String,
    module: Arc<[u8]>,
}

fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

fn read(path: &Path, most: u64) -> Result<Vec<u8>> {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let about = fs::metadata(path)
        .map_err(|error| PluginError::Invalid(format!("{name} could not be read: {error}")))?;
    if !about.is_file() || about.len() > most {
        return Err(PluginError::TooLarge(name));
    }
    Ok(fs::read(path)?)
}

impl Plugin {
    pub fn load(folder: &Path) -> Result<Self> {
        let text = String::from_utf8(read(&folder.join(MANIFEST), MAX_MANIFEST)?)
            .map_err(|_| PluginError::Invalid(format!("{MANIFEST} is not text")))?;
        Self::read_parts(text, |name| read(&folder.join(name), MAX_MODULE))
    }

    /// Validate and retain the exact files fetched from a catalog.
    pub fn from_files(manifest: Vec<u8>, module: Vec<u8>) -> Result<Self> {
        if manifest.len() as u64 > MAX_MANIFEST {
            return Err(PluginError::TooLarge(MANIFEST.into()));
        }
        let text = String::from_utf8(manifest)
            .map_err(|_| PluginError::Invalid(format!("{MANIFEST} is not text")))?;
        Self::read_parts(text, |_| Ok(module))
    }

    fn read_parts(text: String, module: impl FnOnce(&str) -> Result<Vec<u8>>) -> Result<Self> {
        let manifest: Manifest = toml::from_str(&text)
            .map_err(|error| PluginError::Invalid(format!("{MANIFEST}: {}", error.message())))?;
        let problem = if !plain_name(&manifest.id) {
            Some("the id may only have letters, digits, - and _".to_owned())
        } else if manifest.name.trim().is_empty() || manifest.commands.is_empty() {
            Some("it needs a name and at least one command".to_owned())
        } else if manifest.module.contains(['/', '\\', ':'])
            || manifest.module.eq_ignore_ascii_case(MANIFEST)
            || Path::new(&manifest.module).file_name().is_none()
        {
            Some("the module has to be next to the manifest".to_owned())
        } else {
            manifest.commands.iter().find_map(|command| {
                if !plain_name(&command.id) || command.title.trim().is_empty() {
                    Some(format!("the command {:?} has no proper name", command.id))
                } else if command.gives == Gives::Edit && command.reads != Reads::File {
                    Some(format!("{} has to read the file to edit it", command.id))
                } else {
                    None
                }
            })
        };
        if let Some(problem) = problem {
            return Err(PluginError::Invalid(format!("{MANIFEST}: {problem}")));
        }
        let module = module(&manifest.module)?;
        if module.len() as u64 > MAX_MODULE {
            return Err(PluginError::TooLarge(manifest.module));
        }
        let mut hash = Sha256::new();
        hash.update((text.len() as u64).to_le_bytes());
        hash.update(text.as_bytes());
        hash.update(&module);
        let digest = hash
            .finalize()
            .iter()
            .fold(String::new(), |mut digest, byte| {
                let _ = write!(digest, "{byte:02x}");
                digest
            });
        let plugin = Self {
            manifest,
            digest,
            text,
            module: module.into(),
        };
        plugin.check()?;
        Ok(plugin)
    }

    /// Install the validated files as a new plugin without replacing local files.
    pub fn install_new(&self, folder: &Path) -> Result<()> {
        fs::create_dir_all(folder)?;
        let place = folder.join(&self.manifest.id);
        fs::create_dir(&place)?;
        let module = place.join(&self.manifest.module);
        let manifest = place.join(MANIFEST);
        let result =
            fs::write(&module, &self.module).and_then(|()| fs::write(&manifest, &self.text));
        if result.is_err() {
            let _ = fs::remove_file(&manifest);
            let _ = fs::remove_file(&module);
            let _ = fs::remove_dir(place);
        }
        result.map_err(Into::into)
    }

    fn engine() -> Engine {
        let mut config = Config::default();
        config.consume_fuel(true);
        Engine::new(&config)
    }

    /// The module must be valid, offer its commands and want nothing.
    fn check(&self) -> Result<()> {
        let module = Module::new(&Self::engine(), &self.module[..])
            .map_err(|error| PluginError::Invalid(format!("the module is not valid: {error}")))?;
        if let Some(import) = module.imports().next() {
            return Err(PluginError::Invalid(format!(
                "the module wants {}.{}, and plugins get no access to anything outside",
                import.module(),
                import.name()
            )));
        }
        let commands = self.manifest.commands.iter().map(|c| c.id.as_str());
        for name in commands.chain(["memory", "kiln_alloc"]) {
            if module.get_export(name).is_none() {
                return Err(PluginError::Invalid(format!(
                    "the module does not export {name}"
                )));
            }
        }
        Ok(())
    }

    /// Run a command. Blocks until it is done, but not for long.
    pub fn run(&self, command: &str, input: &str) -> Result<String> {
        self.run_with(command, input, FUEL)
    }

    fn run_with(&self, command: &str, input: &str, fuel: u64) -> Result<String> {
        if !self.manifest.commands.iter().any(|c| c.id == command) {
            return Err(PluginError::Invalid(format!("no command {command}")));
        }
        if input.len() > MAX_TEXT {
            return Err(PluginError::TooLarge("the text".into()));
        }
        let failed = |error: wasmi::Error| {
            if error.as_trap_code() == Some(wasmi::TrapCode::OutOfFuel) {
                PluginError::OutOfTime
            } else {
                PluginError::Failed(error.to_string())
            }
        };
        let engine = Self::engine();
        let module = Module::new(&engine, &self.module[..]).map_err(failed)?;
        let limits = StoreLimitsBuilder::new()
            .memory_size(MAX_MEMORY)
            .memories(1)
            .tables(8)
            .table_elements(100_000)
            .instances(1)
            .build();
        let mut store = Store::<StoreLimits>::new(&engine, limits);
        store.limiter(|limits| limits);
        store.set_fuel(fuel).map_err(failed)?;
        let instance = Linker::<StoreLimits>::new(&engine)
            .instantiate_and_start(&mut store, &module)
            .map_err(failed)?;
        let memory = instance
            .get_memory(&store, "memory")
            .ok_or_else(|| PluginError::Failed("it has no memory".into()))?;
        let length = input.len() as i32;
        let alloc = instance
            .get_typed_func::<i32, i32>(&store, "kiln_alloc")
            .map_err(failed)?;
        let at = alloc.call(&mut store, length).map_err(failed)?;
        let outside = || PluginError::Failed("it pointed outside its memory".into());
        memory
            .write(&mut store, at as u32 as usize, input.as_bytes())
            .map_err(|_| outside())?;
        let answer = instance
            .get_typed_func::<(i32, i32), i64>(&store, command)
            .map_err(failed)?
            .call(&mut store, (at, length))
            .map_err(failed)? as u64;
        let (start, length) = ((answer >> 32) as usize, (answer & 0xffff_ffff) as usize);
        if length > MAX_TEXT {
            return Err(PluginError::TooLarge("the answer".into()));
        }
        let bytes = start
            .checked_add(length)
            .and_then(|end| memory.data(&store).get(start..end))
            .ok_or_else(outside)?;
        String::from_utf8(bytes.to_vec())
            .map_err(|_| PluginError::Failed("its answer is not text".into()))
    }
}

/// Every installed plugin, and what is wrong with those that do not load.
pub fn installed(folder: &Path) -> Vec<std::result::Result<Plugin, (PathBuf, String)>> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut folders: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.join(MANIFEST).is_file())
        .collect();
    folders.sort();
    folders
        .into_iter()
        .map(|path| Plugin::load(&path).map_err(|error| (path, error.to_string())))
        .collect()
}

/// Copy a plugin into the folder of installed ones, replacing another version.
/// It is not allowed to run by that.
pub fn install(from: &Path, folder: &Path) -> Result<Plugin> {
    let plugin = Plugin::load(from)?;
    let place = folder.join(&plugin.manifest.id);
    fs::create_dir_all(&place)?;
    // What was checked is what gets written, not what is on disk by now.
    fs::write(place.join(&plugin.manifest.module), &plugin.module)?;
    fs::write(place.join(MANIFEST), &plugin.text)?;
    Ok(plugin)
}

/// Remove an installed plugin: its manifest and its module.
pub fn remove(plugin: &Plugin, folder: &Path) -> Result<()> {
    let place = folder.join(&plugin.manifest.id);
    // Keep the manifest until the module is gone. If removal fails, the plugin
    // remains listed and can be retried instead of leaving an orphaned module.
    for path in [place.join(&plugin.manifest.module), place.join(MANIFEST)] {
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    // Stays if someone put other files there.
    let _ = fs::remove_dir(place);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/plugins/tidy");

    fn folder(manifest: &str, module: &str) -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join(MANIFEST), manifest).unwrap();
        let module = wat::parse_str(module).unwrap();
        fs::write(folder.path().join("plugin.wasm"), module).unwrap();
        folder
    }

    fn example() -> tempfile::TempDir {
        let read = |name| fs::read_to_string(Path::new(EXAMPLE).join(name)).unwrap();
        folder(&read(MANIFEST), &read("plugin.wat"))
    }

    const SMALL: &str =
        "id = \"x\"\nname = \"X\"\nversion = \"1\"\n[[commands]]\nid = \"go\"\ntitle = \"Go\"\n";

    fn small(go: &str) -> String {
        format!(
            "(module (memory (export \"memory\") 1)
             (func (export \"kiln_alloc\") (param i32) (result i32) (i32.const 0))
             (func (export \"go\") (param i32 i32) (result i64) {go}))"
        )
    }

    #[test]
    fn the_shipped_example_is_up_to_date_and_works() {
        let built = example();
        let shipped = Plugin::load(Path::new(EXAMPLE)).unwrap();
        let plugin = Plugin::load(built.path()).unwrap();
        assert_eq!(shipped.digest, plugin.digest);
        let untidy = "int é;  \r\n\t\nvoid loop() {}\t ";
        assert_eq!(
            plugin.run("trim", untidy).unwrap(),
            "int é;\r\n\nvoid loop() {}"
        );
        assert_eq!(plugin.run("trim", "").unwrap(), "");
        assert_eq!(plugin.run("lines", &"a\n".repeat(120)).unwrap(), "120");
        let long = "x \n".repeat(100_000);
        assert_eq!(plugin.run("trim", &long).unwrap().len(), 200_000);
    }

    #[test]
    fn installing_copies_and_a_change_gets_another_digest() {
        let source = example();
        let place = tempfile::tempdir().unwrap();
        let plugin = install(source.path(), place.path()).unwrap();
        let found = installed(place.path());
        let found = found[0].as_ref().unwrap();
        assert_eq!(found.digest, plugin.digest);
        let manifest = place.path().join("tidy").join(MANIFEST);
        let text = fs::read_to_string(&manifest).unwrap();
        fs::write(&manifest, text.replace("build_output", "serial")).unwrap();
        let changed = installed(place.path());
        assert_ne!(changed[0].as_ref().unwrap().digest, plugin.digest);
        remove(&plugin, place.path()).unwrap();
        assert!(installed(place.path()).is_empty());
        assert!(!place.path().join("tidy").exists());
    }

    #[test]
    fn a_failed_remove_keeps_the_plugin_retryable() {
        let source = example();
        let place = tempfile::tempdir().unwrap();
        let plugin = install(source.path(), place.path()).unwrap();
        let module = place.path().join("tidy/plugin.wasm");
        fs::remove_file(&module).unwrap();
        fs::create_dir(&module).unwrap();

        assert!(remove(&plugin, place.path()).is_err());
        assert!(place.path().join("tidy/plugin.toml").is_file());
        assert_eq!(installed(place.path()).len(), 1);

        fs::remove_dir(&module).unwrap();
        remove(&plugin, place.path()).unwrap();
        assert!(!place.path().join("tidy").exists());
    }

    #[test]
    fn a_module_that_wants_something_is_refused() {
        let module = small("(i64.const 0)").replace(
            "(module ",
            "(module (import \"wasi_snapshot_preview1\" \"fd_write\" (func)) ",
        );
        let error = Plugin::load(folder(SMALL, &module).path()).unwrap_err();
        assert!(error.to_string().contains("fd_write"), "{error}");
    }

    #[test]
    fn a_module_cannot_hang_grow_or_read_beyond_itself() {
        let load = |go: &str| Plugin::load(folder(SMALL, &small(go)).path()).unwrap();
        let endless = load("(loop $again (br $again)) (i64.const 0)");
        let stopped = endless.run_with("go", "", 1_000_000);
        assert!(
            matches!(stopped, Err(PluginError::OutOfTime)),
            "{stopped:?}"
        );
        let greedy = load("(i64.extend_i32_s (memory.grow (i32.const 60000)))");
        assert!(greedy.run("go", "").is_err());
        let nosy = load("(i64.const 0x0000fff000000100)");
        assert!(matches!(nosy.run("go", ""), Err(PluginError::Failed(_))));
        assert!(load("unreachable").run("go", "").is_err());
        assert!(load("(i64.const 0)").run("other", "").is_err());
    }

    #[test]
    fn a_manifest_cannot_point_elsewhere() {
        for (from, to) in [
            ("id = \"x\"", "id = \"../x\""),
            ("version", "module = \"../plugin.wasm\"\nversion"),
            ("title = \"Go\"", "title = \"Go\"\ngives = \"edit\""),
            ("version", "network = true\nversion"),
        ] {
            let manifest = SMALL.replacen(from, to, 1);
            let folder = folder(&manifest, &small("(i64.const 0)"));
            assert!(Plugin::load(folder.path()).is_err(), "{manifest}");
        }
    }
}
