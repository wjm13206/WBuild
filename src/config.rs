//! TOML configuration model and loader.
//!
//! The configuration stays intentionally small: a project block, a few global
//! knobs, compiler hints, profiles and a map of build targets. Everything is
//! statically typed and validated before any compilation happens.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer};

use crate::util;

pub const DEFAULT_CONFIG: &str = "wbuild.toml";

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub project: Project,
    #[serde(default)]
    pub build: Build,
    #[serde(default)]
    pub compiler: Compiler,
    #[serde(default)]
    pub profiles: BTreeMap<String, Profile>,
    /// Named toolchain presets, declared as `[toolchain.<name>]`.
    #[serde(default)]
    pub toolchain: BTreeMap<String, ToolchainPreset>,
    /// Build targets, declared as `[target.<name>]`.
    #[serde(default)]
    pub target: BTreeMap<String, Target>,
    /// Project-wide interpolation variables, declared as `[vars]`.
    #[serde(default)]
    pub vars: BTreeMap<String, String>,
    /// Environment passed to tasks and overlaid onto the process environment
    /// when running them, declared as `[env]`.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Shell tasks, declared as `[task.<name>]`.
    #[serde(default)]
    pub task: BTreeMap<String, Task>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub name: String,
    #[serde(default = "default_version")]
    pub version: String,
    /// Project root, relative to the configuration file. Defaults to `.`.
    #[serde(default = "default_dot")]
    pub root: String,
    /// Directory for build artifacts. Defaults to `build`.
    #[serde(default = "default_out_dir")]
    pub out_dir: String,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Build {
    #[serde(default = "default_profile")]
    pub profile: String,
    /// Number of parallel jobs. `0` means "detect from the machine".
    #[serde(default)]
    pub jobs: usize,
    /// Enable the content-addressed local cache.
    #[serde(default = "default_true")]
    pub cache: bool,
    /// Directory for state, cache and dependency files. Defaults to `.wbuild`.
    #[serde(default = "default_state_dir")]
    pub state_dir: String,
    /// Override the cache root, e.g. a shared directory on a fast disk. Empty
    /// keeps `<state_dir>/cache`; `WBUILD_CACHE_DIR` wins over this value.
    #[serde(default)]
    pub cache_dir: String,
    /// Default budget for `wbuild cache gc`, e.g. `"5G"`. Empty means unset.
    #[serde(default)]
    pub cache_max_size: String,
    /// Collect a `timings.json` performance report.
    #[serde(default)]
    pub timings: bool,
}

impl Default for Build {
    fn default() -> Self {
        Self {
            profile: default_profile(),
            jobs: 0,
            cache: true,
            state_dir: default_state_dir(),
            cache_dir: String::new(),
            cache_max_size: String::new(),
            timings: false,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Compiler {
    #[serde(default = "auto")]
    pub cc: String,
    #[serde(default = "auto")]
    pub cxx: String,
    #[serde(default = "auto")]
    pub rustc: String,
    #[serde(default = "auto")]
    pub asm: String,
    #[serde(default = "auto")]
    pub ar: String,
    #[serde(default = "auto")]
    pub linker: String,
    /// Target triple for cross compilation.
    #[serde(default)]
    pub target: Option<String>,
    /// Cross compilation sysroot.
    #[serde(default)]
    pub sysroot: Option<String>,
    /// Extra directories searched before `PATH` when detecting tools.
    #[serde(default)]
    pub extra_paths: Vec<String>,
    #[serde(default)]
    pub defines: Vec<String>,
    #[serde(default)]
    pub include: Vec<String>,
    #[serde(default)]
    pub cflags: Vec<String>,
    #[serde(default)]
    pub cxxflags: Vec<String>,
    #[serde(default)]
    pub asmflags: Vec<String>,
    #[serde(default)]
    pub rustflags: Vec<String>,
    #[serde(default)]
    pub ldflags: Vec<String>,
}

impl Default for Compiler {
    fn default() -> Self {
        Self {
            cc: auto(),
            cxx: auto(),
            rustc: auto(),
            asm: auto(),
            ar: auto(),
            linker: auto(),
            target: None,
            sysroot: None,
            extra_paths: Vec::new(),
            defines: Vec::new(),
            include: Vec::new(),
            cflags: Vec::new(),
            cxxflags: Vec::new(),
            asmflags: Vec::new(),
            rustflags: Vec::new(),
            ldflags: Vec::new(),
        }
    }
}

/// A named set of compiler overrides that a target can select with
/// `toolchain = "<name>"`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolchainPreset {
    /// Shorthand for setting both `cc` and `linker` (and deriving `cxx`).
    pub compiler: Option<String>,
    pub cc: Option<String>,
    pub cxx: Option<String>,
    pub rustc: Option<String>,
    pub asm: Option<String>,
    pub ar: Option<String>,
    pub linker: Option<String>,
    pub target: Option<String>,
    pub sysroot: Option<String>,
    #[serde(default)]
    pub extra_paths: Vec<String>,
}

impl ToolchainPreset {
    pub fn apply_to(&self, compiler: &mut Compiler) {
        if let Some(value) = &self.compiler {
            compiler.cc = value.clone();
            compiler.linker = value.clone();
        }
        if let Some(value) = &self.cc {
            compiler.cc = value.clone();
        }
        if let Some(value) = &self.cxx {
            compiler.cxx = value.clone();
        }
        if let Some(value) = &self.rustc {
            compiler.rustc = value.clone();
        }
        if let Some(value) = &self.asm {
            compiler.asm = value.clone();
        }
        if let Some(value) = &self.ar {
            compiler.ar = value.clone();
        }
        if let Some(value) = &self.linker {
            compiler.linker = value.clone();
        }
        if let Some(value) = &self.target {
            compiler.target = Some(value.clone());
        }
        if let Some(value) = &self.sysroot {
            compiler.sysroot = Some(value.clone());
        }
        compiler
            .extra_paths
            .extend(self.extra_paths.iter().cloned());
    }
}

/// Optimization levels. Accepts both `opt = 2` and `opt = "2"` / `"s"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptLevel {
    O0,
    O1,
    O2,
    O3,
    Os,
    Oz,
}

impl OptLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            OptLevel::O0 => "0",
            OptLevel::O1 => "1",
            OptLevel::O2 => "2",
            OptLevel::O3 => "3",
            OptLevel::Os => "s",
            OptLevel::Oz => "z",
        }
    }
}

impl<'de> Deserialize<'de> for OptLevel {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct OptVisitor;
        impl Visitor<'_> for OptVisitor {
            type Value = OptLevel;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an optimization level: 0, 1, 2, 3, s or z")
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<OptLevel, E> {
                match v {
                    0 => Ok(OptLevel::O0),
                    1 => Ok(OptLevel::O1),
                    2 => Ok(OptLevel::O2),
                    3 => Ok(OptLevel::O3),
                    _ => Err(E::custom("optimization level must be 0..=3")),
                }
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<OptLevel, E> {
                self.visit_u64(v as u64)
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<OptLevel, E> {
                match v {
                    "0" => Ok(OptLevel::O0),
                    "1" => Ok(OptLevel::O1),
                    "2" => Ok(OptLevel::O2),
                    "3" => Ok(OptLevel::O3),
                    "s" | "S" => Ok(OptLevel::Os),
                    "z" | "Z" => Ok(OptLevel::Oz),
                    other => Err(E::custom(format!(
                        "unknown optimization level `{other}` (use 0, 1, 2, 3, s or z)"
                    ))),
                }
            }
        }
        deserializer.deserialize_any(OptVisitor)
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    /// Inherit unset fields from another profile (`release`, `debug`, ...).
    pub extends: Option<String>,
    pub opt: Option<OptLevel>,
    /// Emit debug information.
    pub debug: Option<bool>,
    pub lto: Option<bool>,
    #[serde(default)]
    pub defines: Vec<String>,
    #[serde(default)]
    pub cflags: Vec<String>,
    #[serde(default)]
    pub cxxflags: Vec<String>,
    #[serde(default)]
    pub asmflags: Vec<String>,
    #[serde(default)]
    pub rustflags: Vec<String>,
    #[serde(default)]
    pub ldflags: Vec<String>,
}

/// Fully resolved profile after applying built-in defaults and inheritance.
#[derive(Debug, Clone)]
pub struct ResolvedProfile {
    pub name: String,
    pub opt: OptLevel,
    pub debug: bool,
    pub lto: bool,
    pub defines: Vec<String>,
    pub cflags: Vec<String>,
    pub cxxflags: Vec<String>,
    pub asmflags: Vec<String>,
    pub rustflags: Vec<String>,
    pub ldflags: Vec<String>,
}

impl Config {
    /// Load a configuration file. When `explicit` is `None` we walk up from the
    /// current directory looking for `wbuild.toml`.
    pub fn load(explicit: Option<&Path>) -> Result<LoadedConfig> {
        let path = match explicit {
            Some(p) => {
                let p = if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    util::current_dir().join(p)
                };
                if !p.is_file() {
                    bail!("configuration file `{}` does not exist", p.display());
                }
                util::normalize(&p)
            }
            None => find_config()?,
        };

        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("cannot read `{}`", path.display()))?;
        let mut config: Config = toml::from_str(&text)
            .with_context(|| format!("invalid TOML in `{}`", path.display()))?;
        config.validate()?;

        let dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        let root = util::normalize(&util::abs_path(&dir, &config.project.root));
        let out_dir = util::abs_path(&root, &config.project.out_dir);

        Ok(LoadedConfig {
            path,
            dir,
            root,
            out_dir,
            config,
        })
    }

    fn validate(&mut self) -> Result<()> {
        if self.project.name.trim().is_empty() {
            bail!("`project.name` must not be empty");
        }
        if self.project.out_dir.trim().is_empty() {
            bail!("`project.out_dir` must not be empty");
        }
        if self.build.state_dir.trim().is_empty() {
            bail!("`build.state_dir` must not be empty");
        }
        if !self.build.cache_max_size.trim().is_empty()
            && util::parse_size(&self.build.cache_max_size).is_none()
        {
            bail!(
                "`build.cache_max_size` must be a size such as \"512M\" or \"5G\", got `{}`",
                self.build.cache_max_size
            );
        }
        if self.target.is_empty() && self.task.is_empty() {
            bail!("nothing to do: add at least one `[target.<name>]` or `[task.<name>]` table");
        }
        for (name, target) in &self.target {
            if name.trim().is_empty() {
                bail!("target names must not be empty");
            }
            target.validate(name)?;
            if let Some(preset) = &target.toolchain {
                if !self.toolchain.contains_key(preset) {
                    bail!("target `{name}`: unknown toolchain preset `{preset}`");
                }
            }
        }
        for name in self.vars.keys() {
            if !crate::task::is_identifier(name) {
                bail!("`{name}` is not a valid variable name (letters, digits, `_`)");
            }
        }
        for name in self.env.keys() {
            if name.trim().is_empty() {
                bail!("environment variable names must not be empty");
            }
        }
        for (name, task) in &self.task {
            if name.trim().is_empty() {
                bail!("task names must not be empty");
            }
            if self.target.contains_key(name) {
                bail!("`{name}` is declared both as a target and as a task");
            }
            task.validate(name)?;
            for dep in &task.deps {
                if dep == name {
                    bail!("task `{name}` cannot depend on itself");
                }
                if !self.task.contains_key(dep) {
                    if self.target.contains_key(dep) {
                        bail!(
                            "task `{name}`: `{dep}` is a build target, not a task; \
                             depend on tasks only"
                        );
                    }
                    bail!("task `{name}`: unknown dependency `{dep}`");
                }
            }
        }
        // Profile references must resolve.
        for profile in self.profiles.keys() {
            self.resolve_profile(profile)?;
        }
        Ok(())
    }

    /// Resolve a profile, applying built-in defaults and `extends` chains.
    pub fn resolve_profile(&self, name: &str) -> Result<ResolvedProfile> {
        let mut chain = Vec::new();
        self.resolve_profile_inner(name, &mut chain)
    }

    fn resolve_profile_inner(
        &self,
        name: &str,
        chain: &mut Vec<String>,
    ) -> Result<ResolvedProfile> {
        if chain.iter().any(|n| n == name) {
            bail!(
                "profile inheritance cycle: {} -> {}",
                chain.join(" -> "),
                name
            );
        }
        if chain.len() > 32 {
            bail!("profile inheritance is too deep at `{name}`");
        }
        chain.push(name.to_string());
        let result = self.build_profile(name, chain);
        chain.pop();
        result
    }

    fn build_profile(&self, name: &str, chain: &mut Vec<String>) -> Result<ResolvedProfile> {
        let user = self.profiles.get(name);
        let (mut base_opt, mut base_debug, mut base_lto, base_defines) = match name {
            "debug" => (OptLevel::O0, true, false, Vec::<String>::new()),
            "release" => (OptLevel::O2, false, false, vec!["NDEBUG".to_string()]),
            _ => (OptLevel::O0, true, false, Vec::<String>::new()),
        };

        let mut extends_flags = Profile::default();
        if let Some(user) = user {
            if let Some(parent) = &user.extends {
                let parent_profile = self.resolve_profile_inner(parent, chain)?;
                base_opt = parent_profile.opt;
                base_debug = parent_profile.debug;
                base_lto = parent_profile.lto;
                extends_flags = Profile {
                    extends: None,
                    opt: None,
                    debug: None,
                    lto: None,
                    defines: parent_profile.defines,
                    cflags: parent_profile.cflags,
                    cxxflags: parent_profile.cxxflags,
                    asmflags: parent_profile.asmflags,
                    rustflags: parent_profile.rustflags,
                    ldflags: parent_profile.ldflags,
                };
            }
        }

        let mut flags = extends_flags;
        if let Some(user) = user {
            if let Some(opt) = user.opt {
                base_opt = opt;
            }
            if let Some(debug) = user.debug {
                base_debug = debug;
            }
            if let Some(lto) = user.lto {
                base_lto = lto;
            }
            flags.defines.extend(user.defines.iter().cloned());
            flags.cflags.extend(user.cflags.iter().cloned());
            flags.cxxflags.extend(user.cxxflags.iter().cloned());
            flags.asmflags.extend(user.asmflags.iter().cloned());
            flags.rustflags.extend(user.rustflags.iter().cloned());
            flags.ldflags.extend(user.ldflags.iter().cloned());
        }

        let mut defines = base_defines;
        defines.extend(flags.defines);

        Ok(ResolvedProfile {
            name: name.to_string(),
            opt: base_opt,
            debug: base_debug,
            lto: base_lto,
            defines,
            cflags: flags.cflags,
            cxxflags: flags.cxxflags,
            asmflags: flags.asmflags,
            rustflags: flags.rustflags,
            ldflags: flags.ldflags,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Exe,
    Staticlib,
    Sharedlib,
    /// Compile the sources into object files without linking them.
    Object,
    Rust,
    Cargo,
    /// Run a user-provided program with a fixed argument vector.
    Custom,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Exe => "exe",
            Kind::Staticlib => "staticlib",
            Kind::Sharedlib => "sharedlib",
            Kind::Object => "object",
            Kind::Rust => "rust",
            Kind::Cargo => "cargo",
            Kind::Custom => "custom",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    #[serde(default = "default_kind")]
    pub kind: Kind,
    /// Source globs, directories or individual files.
    #[serde(default)]
    pub sources: Vec<String>,
    /// Globs excluded from `sources`.
    #[serde(default)]
    pub exclude: Vec<String>,
    #[serde(default)]
    pub include: Vec<String>,
    #[serde(default)]
    pub defines: Vec<String>,
    #[serde(default)]
    pub cflags: Vec<String>,
    #[serde(default)]
    pub cxxflags: Vec<String>,
    #[serde(default)]
    pub asmflags: Vec<String>,
    #[serde(default)]
    pub rustflags: Vec<String>,
    #[serde(default)]
    pub ldflags: Vec<String>,
    /// Other WBuild targets this target depends on.
    #[serde(default)]
    pub links: Vec<String>,
    /// System libraries, e.g. `["m", "pthread"]`.
    #[serde(default)]
    pub libs: Vec<String>,
    #[serde(default)]
    pub lib_dirs: Vec<String>,
    /// `pkg-config` packages whose flags are added to this target's compile
    /// (`--cflags`) and link (`--libs`) steps, e.g. `["gtk+-3.0"]`.
    #[serde(default)]
    pub pkg_config: Vec<String>,
    /// C++ standard, e.g. `"17"`.
    pub cxx_std: Option<String>,
    /// Explicit artifact name or path.
    pub output: Option<String>,
    /// Per-target target triple override (cross compilation).
    pub target: Option<String>,
    /// Named toolchain preset (see `[toolchain.<name>]`).
    pub toolchain: Option<String>,
    /// Shorthand for overriding both `cc` and `linker` (and deriving `cxx`).
    pub compiler: Option<String>,
    pub cc: Option<String>,
    pub cxx: Option<String>,
    pub asm: Option<String>,
    pub ar: Option<String>,
    pub linker: Option<String>,
    /// Working directory for custom steps. Defaults to the project root.
    pub workdir: Option<String>,
    /// Redirect a custom step's standard output to this file.
    pub stdout: Option<String>,
    /// NASM output format (`elf64`, `win64`, `macho64`, `bin`, ...).
    pub asm_format: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    // Rust specific.
    pub edition: Option<String>,
    pub crate_type: Option<String>,
    // Cargo specific.
    pub manifest: Option<String>,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    pub cargo_args: Vec<String>,
    // Custom target: run `program` with `args`, reading `inputs` and producing
    // `outputs`. The first output is the primary artifact.
    pub program: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub inputs: Vec<String>,
    #[serde(default)]
    pub outputs: Vec<String>,
    /// Mark this target as a test executable. `wbuild test` builds and runs
    /// every target with `test = true`.
    #[serde(default)]
    pub test: bool,
}

impl Default for Target {
    fn default() -> Self {
        Self {
            kind: Kind::Exe,
            sources: Vec::new(),
            exclude: Vec::new(),
            include: Vec::new(),
            defines: Vec::new(),
            cflags: Vec::new(),
            cxxflags: Vec::new(),
            asmflags: Vec::new(),
            rustflags: Vec::new(),
            ldflags: Vec::new(),
            links: Vec::new(),
            libs: Vec::new(),
            lib_dirs: Vec::new(),
            pkg_config: Vec::new(),
            cxx_std: None,
            output: None,
            target: None,
            toolchain: None,
            compiler: None,
            cc: None,
            cxx: None,
            asm: None,
            ar: None,
            linker: None,
            workdir: None,
            stdout: None,
            asm_format: None,
            env: BTreeMap::new(),
            edition: None,
            crate_type: None,
            manifest: None,
            features: Vec::new(),
            cargo_args: Vec::new(),
            program: None,
            args: Vec::new(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            test: false,
        }
    }
}

impl Target {
    fn validate(&self, name: &str) -> Result<()> {
        for dep in &self.links {
            if dep == name {
                bail!("target `{name}` cannot link to itself");
            }
        }
        for package in &self.pkg_config {
            if package.trim().is_empty()
                || package.starts_with('-')
                || package.contains(char::is_whitespace)
            {
                bail!(
                    "target `{name}`: invalid `pkg_config` package `{package}` \
                     (expected a name such as \"gtk+-3.0\")"
                );
            }
        }
        if !self.pkg_config.is_empty()
            && matches!(self.kind, Kind::Rust | Kind::Cargo | Kind::Custom)
        {
            bail!(
                "target `{name}`: `pkg_config` is only supported for C, C++ and object targets"
            );
        }
        match self.kind {
            Kind::Custom => {
                if self
                    .program
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .is_empty()
                {
                    bail!("target `{name}`: kind \"custom\" requires `program`");
                }
                if self.outputs.is_empty() && self.stdout.is_none() {
                    bail!(
                        "target `{name}`: kind \"custom\" requires at least one output or `stdout`"
                    );
                }
            }
            Kind::Object => {
                if self.sources.is_empty() {
                    bail!("target `{name}`: `sources` must not be empty");
                }
            }
            Kind::Cargo => {
                if self.manifest.is_none() {
                    bail!("target `{name}`: kind \"cargo\" requires `manifest`");
                }
            }
            Kind::Rust => {
                if self.sources.len() != 1 {
                    bail!(
                        "target `{name}`: kind \"rust\" requires exactly one source file (the crate root)"
                    );
                }
            }
            _ => {
                if self.sources.is_empty() {
                    bail!("target `{name}`: `sources` must not be empty");
                }
            }
        }
        Ok(())
    }

    /// True when this target asks for a toolchain different from the global one.
    pub fn has_tool_overrides(&self) -> bool {
        self.toolchain.is_some()
            || self.compiler.is_some()
            || self.cc.is_some()
            || self.cxx.is_some()
            || self.asm.is_some()
            || self.ar.is_some()
            || self.linker.is_some()
    }
}

/// A `[task.<name>]` table: shell command lines plus its dependencies.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    /// Free-form description, shown by `wbuild list` and `wbuild task --list`.
    #[serde(default)]
    pub desc: Option<String>,
    /// Shell command lines, run in order. A single string is accepted too.
    #[serde(default, alias = "commands", alias = "run")]
    pub cmd: CommandList,
    /// Tasks that must finish before this one starts.
    #[serde(default)]
    pub deps: Vec<String>,
    /// Platform filters such as `windows`, `linux/amd64` or `unix`.
    /// An empty list applies everywhere.
    #[serde(default, alias = "on")]
    pub platforms: Vec<String>,
    /// Task-scoped interpolation variables; they win over project `[vars]`.
    #[serde(default)]
    pub vars: BTreeMap<String, String>,
    /// Extra environment variables exported to this task's commands.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

impl Task {
    fn validate(&self, name: &str) -> Result<()> {
        if self.cmd.0.is_empty() || self.cmd.0.iter().all(|line| line.trim().is_empty()) {
            bail!("task `{name}`: `cmd` must not be empty");
        }
        for raw in &self.platforms {
            crate::task::PlatformSpec::parse(raw)
                .with_context(|| format!("task `{name}`: invalid platform filter"))?;
        }
        for key in self.vars.keys() {
            if !crate::task::is_identifier(key) {
                bail!("task `{name}`: `{key}` is not a valid variable name (letters, digits, `_`)");
            }
        }
        for key in self.env.keys() {
            if key.trim().is_empty() {
                bail!("task `{name}`: environment variable names must not be empty");
            }
        }
        if let Some(desc) = &self.desc {
            if desc.trim().is_empty() {
                bail!("task `{name}`: `desc` must not be empty when present");
            }
        }
        Ok(())
    }
}

/// A command payload: either one string or a list of strings.
#[derive(Debug, Clone, Default)]
pub struct CommandList(pub Vec<String>);

impl<'de> Deserialize<'de> for CommandList {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            One(String),
            Many(Vec<String>),
        }
        Ok(match Raw::deserialize(deserializer)? {
            Raw::One(line) => CommandList(vec![line]),
            Raw::Many(lines) => CommandList(lines),
        })
    }
}

/// The configuration plus resolved filesystem locations.
#[derive(Debug, Clone)]
pub struct LoadedConfig {
    /// Path of `wbuild.toml`.
    pub path: PathBuf,
    /// Directory containing the configuration file.
    pub dir: PathBuf,
    /// Project root (where source paths are resolved).
    pub root: PathBuf,
    /// Build artifact directory (absolute).
    pub out_dir: PathBuf,
    pub config: Config,
}

impl LoadedConfig {
    pub fn state_dir(&self) -> PathBuf {
        util::abs_path(&self.root, &self.config.build.state_dir)
    }

    /// Cache root: `WBUILD_CACHE_DIR`, then `build.cache_dir`, then
    /// `<state_dir>/cache`.
    pub fn cache_root(&self) -> PathBuf {
        if let Some(value) = std::env::var_os("WBUILD_CACHE_DIR") {
            if !value.is_empty() {
                return util::abs_path(&self.root, value.to_string_lossy().as_ref());
            }
        }
        let configured = self.config.build.cache_dir.trim();
        if !configured.is_empty() {
            return util::abs_path(&self.root, configured);
        }
        self.state_dir().join("cache")
    }

    pub fn profile(&self, requested: Option<&str>) -> Result<ResolvedProfile> {
        let name = requested.unwrap_or(&self.config.build.profile);
        self.config.resolve_profile(name)
    }
}

fn find_config() -> Result<PathBuf> {
    let mut dir = util::current_dir();
    loop {
        let candidate = dir.join(DEFAULT_CONFIG);
        if candidate.is_file() {
            return Ok(util::normalize(&candidate));
        }
        if !dir.pop() {
            break;
        }
    }
    bail!(
        "could not find `{DEFAULT_CONFIG}` in the current directory or any parent; \
         run `wbuild init` to create one"
    )
}

fn auto() -> String {
    "auto".to_string()
}
fn default_version() -> String {
    "0.1.0".to_string()
}
fn default_dot() -> String {
    ".".to_string()
}
fn default_out_dir() -> String {
    "build".to_string()
}
fn default_profile() -> String {
    "debug".to_string()
}
fn default_true() -> bool {
    true
}
fn default_state_dir() -> String {
    ".wbuild".to_string()
}
fn default_kind() -> Kind {
    Kind::Exe
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
[project]
name = "demo"

[build]
profile = "release"

[target.app]
kind = "exe"
sources = ["src/*.c"]
links = ["core"]

[target.core]
kind = "staticlib"
sources = ["core/*.c"]

[profiles.release]
opt = 3
defines = ["FAST=1"]
"#;

    #[test]
    fn parses_sample_config() {
        let cfg: Config = toml::from_str(SAMPLE).unwrap();
        assert_eq!(cfg.project.name, "demo");
        assert_eq!(cfg.target.len(), 2);
        assert_eq!(cfg.target["app"].links, vec!["core"]);
        let profile = cfg.resolve_profile("release").unwrap();
        assert_eq!(profile.opt, OptLevel::O3);
        assert!(profile.defines.contains(&"FAST=1".to_string()));
        assert!(profile.defines.contains(&"NDEBUG".to_string()));
    }

    #[test]
    fn profile_inheritance_works() {
        let cfg: Config = toml::from_str(
            r#"
[project]
name = "demo"
[target.a]
sources = ["a.c"]
[profiles.release]
opt = 2
[profiles.sanitize]
extends = "debug"
cflags = ["-fsanitize=address"]
"#,
        )
        .unwrap();
        let profile = cfg.resolve_profile("sanitize").unwrap();
        assert_eq!(profile.opt, OptLevel::O0);
        assert!(profile.debug);
        assert_eq!(profile.cflags, vec!["-fsanitize=address"]);
    }

    #[test]
    fn profile_cycle_is_rejected() {
        let cfg: Config = toml::from_str(
            r#"
[project]
name = "demo"
[target.a]
sources = ["a.c"]
[profiles.a]
extends = "b"
[profiles.b]
extends = "a"
"#,
        )
        .unwrap();
        assert!(cfg.resolve_profile("a").is_err());
    }

    #[test]
    fn opt_level_accepts_strings() {
        let cfg: Config = toml::from_str(
            r#"
[project]
name = "demo"
[target.a]
sources = ["a.c"]
[profiles.weird]
opt = "s"
"#,
        )
        .unwrap();
        assert_eq!(cfg.resolve_profile("weird").unwrap().opt, OptLevel::Os);
    }

    #[test]
    fn parses_object_and_custom_targets() {
        let cfg: Config = toml::from_str(
            r#"
[project]
name = "demo"

[target.obj]
kind = "object"
sources = ["src/a.c"]

[target.gen]
kind = "custom"
program = "tool"
args = ["--in", "a.txt", "--out", "gen/b.c"]
inputs = ["a.txt"]
outputs = ["gen/b.c", "gen/b.h"]

[target.suite]
kind = "exe"
sources = ["tests/*.c"]
test = true
"#,
        )
        .unwrap();
        assert_eq!(cfg.target["obj"].kind, Kind::Object);
        let custom = &cfg.target["gen"];
        assert_eq!(custom.kind, Kind::Custom);
        assert_eq!(custom.program.as_deref(), Some("tool"));
        assert_eq!(custom.outputs.len(), 2);
        assert!(cfg.target["suite"].test);
    }

    #[test]
    fn parses_toolchain_presets_and_target_overrides() {
        let cfg: Config = toml::from_str(
            r#"
[project]
name = "demo"

[toolchain.musl]
compiler = "musl-gcc"
target = "x86_64-linux-musl"

[target.app]
sources = ["src/main.c"]
toolchain = "musl"
workdir = "sub"
stdout = "out/log.txt"
asm_format = "bin"

[target.asm]
kind = "object"
sources = ["boot/start.nasm"]
output = "start.bin"
asm_format = "bin"
"#,
        )
        .unwrap();
        let app = &cfg.target["app"];
        assert_eq!(app.toolchain.as_deref(), Some("musl"));
        assert_eq!(app.workdir.as_deref(), Some("sub"));
        assert_eq!(app.stdout.as_deref(), Some("out/log.txt"));
        assert_eq!(app.asm_format.as_deref(), Some("bin"));
        let preset = &cfg.toolchain["musl"];
        assert_eq!(preset.compiler.as_deref(), Some("musl-gcc"));
        assert_eq!(preset.target.as_deref(), Some("x86_64-linux-musl"));
        assert_eq!(cfg.target["asm"].output.as_deref(), Some("start.bin"));
    }

    #[test]
    fn custom_target_requires_program_and_outputs() {
        let missing_program: Config = toml::from_str(
            r#"
[project]
name = "demo"
[target.gen]
kind = "custom"
outputs = ["out.c"]
"#,
        )
        .unwrap();
        assert!(missing_program.target["gen"].validate("gen").is_err());

        let missing_output: Config = toml::from_str(
            r#"
[project]
name = "demo"
[target.gen]
kind = "custom"
program = "tool"
"#,
        )
        .unwrap();
        assert!(missing_output.target["gen"].validate("gen").is_err());
    }

    fn task_config(text: &str) -> Config {
        toml::from_str(text).unwrap()
    }

    #[test]
    fn parses_tasks_vars_and_env() {
        let cfg = task_config(
            r#"
[project]
name = "demo"

[vars]
CC = "clang"
PREFIX = "build/out"

[env]
RUST_BACKTRACE = "1"

[task.hello]
desc = "say hello"
cmd = "echo hello $CC"

[task.build]
desc = "build it"
cmd = ["echo one", "echo two"]
deps = ["hello"]
platforms = ["linux", "windows/amd64"]
vars = { TARGET = "release" }
env = { LOCAL = "1" }
"#,
        );
        assert_eq!(cfg.vars["CC"], "clang");
        assert_eq!(cfg.env["RUST_BACKTRACE"], "1");
        let hello = &cfg.task["hello"];
        assert_eq!(hello.desc.as_deref(), Some("say hello"));
        assert_eq!(hello.cmd.0, vec!["echo hello $CC"]);
        let build = &cfg.task["build"];
        assert_eq!(build.cmd.0.len(), 2);
        assert_eq!(build.deps, vec!["hello"]);
        assert_eq!(build.platforms, vec!["linux", "windows/amd64"]);
        assert_eq!(build.vars["TARGET"], "release");
        assert_eq!(build.env["LOCAL"], "1");
    }

    #[test]
    fn task_command_accepts_aliases_and_a_bare_target_only_config() {
        let cfg = task_config(
            r#"
[project]
name = "demo"

[task.run]
run = "echo hi"
on = ["unix"]
"#,
        );
        assert_eq!(cfg.task["run"].cmd.0, vec!["echo hi"]);
        assert_eq!(cfg.task["run"].platforms, vec!["unix"]);
        // A configuration made only of tasks is valid: no build targets needed.
        let mut cfg = cfg;
        cfg.validate().unwrap();
    }

    #[test]
    fn task_validation_rejects_bad_configurations() {
        let empty_cmd = task_config(
            r#"
[project]
name = "demo"
[task.noop]
desc = "nothing"
"#,
        );
        assert!(empty_cmd.task["noop"].validate("noop").is_err());

        let bad_platform = task_config(
            r#"
[project]
name = "demo"
[task.bad]
cmd = "echo x"
platforms = ["plan9"]
"#,
        );
        assert!(bad_platform.task["bad"].validate("bad").is_err());

        let bad_var = task_config(
            r#"
[project]
name = "demo"
[task.bad]
cmd = "echo x"
vars = { "1bad" = "x" }
"#,
        );
        assert!(bad_var.task["bad"].validate("bad").is_err());
    }

    #[test]
    fn task_dependencies_must_exist_and_be_tasks() {
        let unknown = task_config(
            r#"
[project]
name = "demo"
[task.a]
cmd = "echo a"
deps = ["missing"]
"#,
        );
        let mut unknown = unknown;
        assert!(unknown
            .validate()
            .unwrap_err()
            .to_string()
            .contains("unknown dependency"));

        let self_dep = task_config(
            r#"
[project]
name = "demo"
[task.a]
cmd = "echo a"
deps = ["a"]
"#,
        );
        let mut self_dep = self_dep;
        assert!(self_dep
            .validate()
            .unwrap_err()
            .to_string()
            .contains("itself"));

        let target_dep = task_config(
            r#"
[project]
name = "demo"
[target.app]
sources = ["a.c"]
[task.a]
cmd = "echo a"
deps = ["app"]
"#,
        );
        let mut target_dep = target_dep;
        assert!(target_dep
            .validate()
            .unwrap_err()
            .to_string()
            .contains("build target"));
    }

    #[test]
    fn target_and_task_names_must_not_collide() {
        let mut cfg = task_config(
            r#"
[project]
name = "demo"
[target.app]
sources = ["a.c"]
[task.app]
cmd = "echo app"
"#,
        );
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn empty_config_is_rejected() {
        let mut cfg = task_config(
            r#"
[project]
name = "demo"
"#,
        );
        assert!(cfg.validate().is_err());
    }
}
