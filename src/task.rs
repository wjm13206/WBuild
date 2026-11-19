//! Declarative shell tasks, declared as `[task.<name>]`.
//!
//! Build targets are pure command vectors: WBuild never routes them through a
//! shell, and every command is fingerprinted so it can be skipped when nothing
//! changed. Tasks are the deliberate escape hatch for everything that is not a
//! compile step (formatting, linting, packaging, deployment). A task is a list
//! of shell command lines, executed in order, connected by `deps`:
//!
//! ```toml
//! [task.fmt]
//! desc = "format the sources"
//! cmd = "cargo fmt --all"
//!
//! [task.check]
//! deps = ["fmt"]
//! platforms = ["linux", "windows/amd64"]
//! cmd = ["cargo clippy", "cargo test"]
//! ```
//!
//! Three pieces of `zrun` semantics are reproduced here:
//!
//! * **platform filters** — `platforms = ["windows", "linux/arm64"]` restricts a
//!   task to a set of hosts; an empty list means "every host".
//! * **variable interpolation** — `$NAME` and `${NAME}` are expanded from task
//!   vars, project vars, `[env]`, the built-ins `$OS` / `$ARCH` / `$ARGS` and
//!   the process environment, in that order; `$$` yields a literal `$`.
//! * **dependency ordering** — `deps` are topologically sorted, cycles are an
//!   error reported with the offending path.
//!
//! Unlike build steps, tasks are not incremental: they run every time they are
//! asked for, and their exit code is the exit code of the first failing
//! command.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;
use std::time::Instant;

use anyhow::{bail, Context, Result};

use crate::config::{LoadedConfig, Task};
use crate::engine::Painter;
use crate::util;

/// A task requested from the command line.
pub struct TaskRequest {
    /// Task names to run; empty means "every task that applies to this host".
    pub names: Vec<String>,
    /// Extra arguments exposed to commands as `$ARGS`.
    pub args: Vec<String>,
    /// Print the commands without executing them.
    pub dry_run: bool,
    /// Suppress the banner and color.
    pub quiet: bool,
}

/// The machine a task is selected for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host {
    pub os: String,
    pub arch: String,
}

impl Host {
    /// The host WBuild is running on, in normalized form.
    pub fn detect() -> Self {
        Self::new(std::env::consts::OS, std::env::consts::ARCH)
    }

    pub fn new(os: &str, arch: &str) -> Self {
        Self {
            os: normalize_os(os),
            arch: normalize_arch(arch),
        }
    }

    fn label(&self) -> String {
        format!("{}/{}", self.os, self.arch)
    }
}

/// Normalize an operating system name.
///
/// Aliases (`darwin`, `osx`, `win32`, ...) collapse onto one spelling so that a
/// configuration written on one machine keeps working on another.
pub fn normalize_os(os: &str) -> String {
    match os.trim().to_ascii_lowercase().as_str() {
        "windows" | "win" | "win32" | "win64" | "nt" => "windows",
        "linux" | "gnu" => "linux",
        "macos" | "darwin" | "osx" | "mac" => "macos",
        "unix" | "posix" => "unix",
        "freebsd" => "freebsd",
        "openbsd" => "openbsd",
        "netbsd" => "netbsd",
        "dragonfly" => "dragonfly",
        "android" => "android",
        "ios" => "ios",
        "tvos" => "tvos",
        "watchos" => "watchos",
        "visionos" => "visionos",
        "solaris" => "solaris",
        "illumos" => "illumos",
        "aix" => "aix",
        "haiku" => "haiku",
        "fuchsia" => "fuchsia",
        "redox" => "redox",
        "wasi" => "wasi",
        "emscripten" => "emscripten",
        other => other,
    }
    .to_string()
}

/// Normalize an architecture name. `64` and `x86_64` both mean `amd64`.
pub fn normalize_arch(arch: &str) -> String {
    match arch.trim().to_ascii_lowercase().as_str() {
        "amd64" | "x86_64" | "x86-64" | "x64" | "64bit" | "64" => "amd64",
        "386" | "x86" | "i386" | "i486" | "i586" | "i686" | "32bit" | "32" | "x86_32" => "386",
        "arm64" | "aarch64" | "arm64e" | "arm64ec" => "arm64",
        "arm" | "armv6" | "armv7" | "armv7l" | "armhf" => "arm",
        other => other,
    }
    .to_string()
}

/// The operating systems worth listing in error messages.
const KNOWN_OS: &[&str] = &[
    "windows",
    "linux",
    "macos",
    "unix",
    "freebsd",
    "openbsd",
    "netbsd",
    "dragonfly",
    "android",
    "ios",
    "tvos",
    "watchos",
    "visionos",
    "solaris",
    "illumos",
    "aix",
    "haiku",
    "fuchsia",
    "redox",
    "wasi",
    "emscripten",
];

/// One element of a `platforms` list: either "always" or `os` / `os/arch`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlatformSpec {
    Any,
    Os { os: String, arch: Option<String> },
}

impl PlatformSpec {
    pub fn parse(raw: &str) -> Result<Self> {
        let token = raw.trim().to_ascii_lowercase();
        if token.is_empty() {
            bail!("empty platform filter");
        }
        if matches!(token.as_str(), "default" | "any" | "all" | "*") {
            return Ok(PlatformSpec::Any);
        }
        let (os_part, arch_part) = match token.split_once('/') {
            Some((os, arch)) => (os.trim(), Some(arch.trim())),
            None => (token.as_str(), None),
        };
        if os_part.is_empty() {
            bail!("platform filter `{raw}` has an empty operating system");
        }
        let os = normalize_os(os_part);
        if !KNOWN_OS.contains(&os.as_str()) {
            bail!(
                "unknown operating system `{os_part}` in platform filter `{raw}` \
                 (expected one of: {})",
                KNOWN_OS.join(", ")
            );
        }
        let arch = match arch_part {
            None => None,
            Some("" | "default" | "any" | "all" | "*") => None,
            Some(arch) => {
                let arch = normalize_arch(arch);
                if !is_known_arch(&arch) {
                    bail!(
                        "unknown architecture `{arch}` in platform filter `{raw}` \
                         (expected one of: amd64, 386, arm, arm64)"
                    );
                }
                Some(arch)
            }
        };
        Ok(PlatformSpec::Os { os, arch })
    }

    pub fn matches(&self, host: &Host) -> bool {
        match self {
            PlatformSpec::Any => true,
            PlatformSpec::Os { os, arch } => {
                let os_matches = if os == "unix" {
                    is_unix(&host.os)
                } else {
                    *os == host.os
                };
                os_matches && arch.as_ref().is_none_or(|arch| *arch == host.arch)
            }
        }
    }
}

fn is_known_arch(arch: &str) -> bool {
    matches!(
        arch,
        "amd64" | "386" | "arm" | "arm64" | "riscv64" | "ppc64le" | "s390x" | "loongarch64"
    )
}

fn is_unix(os: &str) -> bool {
    matches!(
        os,
        "linux"
            | "macos"
            | "freebsd"
            | "openbsd"
            | "netbsd"
            | "dragonfly"
            | "android"
            | "ios"
            | "tvos"
            | "watchos"
            | "visionos"
            | "solaris"
            | "illumos"
            | "aix"
            | "haiku"
            | "redox"
    )
}

/// Parse and evaluate a task's `platforms` list against `host`.
///
/// An empty list applies everywhere; otherwise any matching entry is enough.
pub fn applies(task: &Task, host: &Host) -> Result<bool> {
    if task.platforms.is_empty() {
        return Ok(true);
    }
    for raw in &task.platforms {
        if PlatformSpec::parse(raw)?.matches(host) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// True for names usable as `$NAME` variables.
pub fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Expand `$NAME`, `${NAME}` and `$$` in task payloads.
pub struct Interpolator {
    vars: BTreeMap<String, String>,
}

impl Interpolator {
    /// Build the variable table for one task.
    ///
    /// Precedence, lowest first: process environment, `$OS` / `$ARCH` / `$ARGS`,
    /// project `[env]`, project `[vars]`, task `env`, task `vars`.
    pub fn new(loaded: &LoadedConfig, task: &Task, args: &[String]) -> Self {
        let mut vars: BTreeMap<String, String> = BTreeMap::new();
        for (key, value) in std::env::vars_os() {
            if let (Some(key), Some(value)) = (key.to_str(), value.to_str()) {
                vars.insert(key.to_string(), value.to_string());
            }
        }
        let host = Host::detect();
        vars.insert("OS".to_string(), host.os.clone());
        vars.insert("ARCH".to_string(), host.arch.clone());
        vars.insert("ARGS".to_string(), join_args(args));
        for (key, value) in &loaded.config.env {
            vars.insert(key.clone(), value.clone());
        }
        for (key, value) in &loaded.config.vars {
            vars.insert(key.clone(), value.clone());
        }
        for (key, value) in &task.env {
            vars.insert(key.clone(), value.clone());
        }
        for (key, value) in &task.vars {
            vars.insert(key.clone(), value.clone());
        }
        Self { vars }
    }

    /// Resolve a variable, failing loudly instead of substituting an empty string.
    pub fn lookup(&self, name: &str) -> Result<String> {
        match self.vars.get(name) {
            Some(value) => Ok(value.clone()),
            None => bail!("undefined variable `${name}` (write `$$` for a literal `$`)"),
        }
    }

    pub fn expand(&self, text: &str) -> Result<String> {
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let mut out = String::with_capacity(text.len());
        let mut i = 0;
        while i < chars.len() {
            let (_, c) = chars[i];
            if c != '$' {
                out.push(c);
                i += 1;
                continue;
            }
            // `$$` is an escaped dollar sign, never a variable reference.
            if let Some((_, '$')) = chars.get(i + 1).copied() {
                out.push('$');
                i += 2;
                continue;
            }
            // `${NAME}` - the braces allow names the bare form cannot express.
            if let Some((_, '{')) = chars.get(i + 1).copied() {
                let mut name = String::new();
                let mut j = i + 2;
                while j < chars.len() && chars[j].1 != '}' {
                    name.push(chars[j].1);
                    j += 1;
                }
                if j >= chars.len() {
                    bail!("unterminated `${{...}}` in `{text}`");
                }
                if name.trim().is_empty() {
                    bail!("empty variable name in `{text}`");
                }
                out.push_str(&self.lookup(name.trim())?);
                i = j + 1;
                continue;
            }
            // `$NAME`
            if let Some((_, first)) = chars.get(i + 1).copied() {
                if first.is_ascii_alphabetic() || first == '_' {
                    let mut name = String::new();
                    let mut j = i + 1;
                    while j < chars.len() {
                        let c = chars[j].1;
                        if c.is_ascii_alphanumeric() || c == '_' {
                            name.push(c);
                            j += 1;
                        } else {
                            break;
                        }
                    }
                    out.push_str(&self.lookup(&name)?);
                    i = j;
                    continue;
                }
            }
            // A lone `$` stays as it is, so shell snippets keep working.
            out.push('$');
            i += 1;
        }
        Ok(out)
    }
}

/// Quote `$ARGS` elements that would otherwise split into several words.
fn join_args(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            if arg.is_empty() || arg.contains([' ', '\t', '"', '\'']) {
                format!("\"{}\"", arg.replace('"', "\\\""))
            } else {
                arg.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn collect_included(
    tasks: &BTreeMap<String, Task>,
    name: &str,
    host: &Host,
    included: &mut BTreeSet<String>,
) -> Result<()> {
    if included.contains(name) {
        return Ok(());
    }
    let Some(task) = tasks.get(name) else {
        bail!("unknown task `{name}` (referenced by `deps`)");
    };
    if !applies(task, host)? {
        // A task that does not apply takes its whole subtree with it.
        return Ok(());
    }
    included.insert(name.to_string());
    for dep in &task.deps {
        collect_included(tasks, dep, host, included)?;
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Visiting,
    Done,
}

fn topo(
    tasks: &BTreeMap<String, Task>,
    name: &str,
    included: &BTreeSet<String>,
    marks: &mut BTreeMap<String, Mark>,
    stack: &mut Vec<String>,
    order: &mut Vec<String>,
) -> Result<()> {
    match marks.get(name) {
        Some(Mark::Done) => return Ok(()),
        Some(Mark::Visiting) => {
            let start = stack.iter().position(|n| n == name).unwrap_or(0);
            let mut path: Vec<String> = stack[start..].to_vec();
            path.push(name.to_string());
            bail!("dependency cycle between tasks: {}", path.join(" -> "));
        }
        None => {}
    }
    marks.insert(name.to_string(), Mark::Visiting);
    stack.push(name.to_string());
    if let Some(task) = tasks.get(name) {
        for dep in &task.deps {
            if included.contains(dep) {
                topo(tasks, dep, included, marks, stack, order)?;
            }
        }
    }
    stack.pop();
    marks.insert(name.to_string(), Mark::Done);
    order.push(name.to_string());
    Ok(())
}

/// Resolve the run order for the requested tasks, dependencies first.
///
/// With no explicit request every task is a root; the result is still ordered so
/// that dependencies run before the tasks that use them.
pub fn resolve(loaded: &LoadedConfig, requested: &[String]) -> Result<Vec<String>> {
    let tasks = &loaded.config.task;
    let host = Host::detect();
    let roots: Vec<String> = if requested.is_empty() {
        tasks.keys().cloned().collect()
    } else {
        for name in requested {
            if !tasks.contains_key(name) {
                if loaded.config.target.contains_key(name) {
                    bail!(
                        "`{name}` is a build target, not a task; \
                         run `wbuild build {name}` or declare a `[task.{name}]`"
                    );
                }
                bail!(
                    "unknown task `{name}`{}",
                    match suggest(name, tasks.keys()) {
                        Some(hint) => format!(" (did you mean `{hint}`?)"),
                        None => String::new(),
                    }
                );
            }
        }
        requested.to_vec()
    };

    let mut included = BTreeSet::new();
    for root in &roots {
        collect_included(tasks, root, &host, &mut included)?;
    }

    let mut order = Vec::new();
    let mut marks = BTreeMap::new();
    let mut stack = Vec::new();
    for root in &roots {
        if included.contains(root) {
            topo(tasks, root, &included, &mut marks, &mut stack, &mut order)?;
        }
    }
    Ok(order)
}

fn suggest<'a>(name: &str, candidates: impl Iterator<Item = &'a String>) -> Option<String> {
    let mut best: Option<(usize, String)> = None;
    for candidate in candidates {
        let distance = edit_distance(&name.to_ascii_lowercase(), &candidate.to_ascii_lowercase());
        if distance <= 2 && best.as_ref().is_none_or(|(d, _)| distance < *d) {
            best = Some((distance, candidate.clone()));
        }
    }
    best.map(|(_, candidate)| candidate)
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0; b.len() + 1];
    for (i, ca) in a.chars().enumerate() {
        current[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = if ca == *cb { 0 } else { 1 };
            current[j + 1] = (prev[j] + cost).min(prev[j + 1] + 1).min(current[j] + 1);
        }
        std::mem::swap(&mut prev, &mut current);
    }
    prev[b.len()]
}

/// A task as shown by `wbuild list` and `wbuild task --list`.
pub struct TaskRow {
    pub name: String,
    pub desc: String,
    pub platforms: String,
    pub deps: String,
    pub applies: bool,
}

pub fn rows(loaded: &LoadedConfig) -> Result<Vec<TaskRow>> {
    let host = Host::detect();
    let mut rows = Vec::with_capacity(loaded.config.task.len());
    for (name, task) in &loaded.config.task {
        rows.push(TaskRow {
            name: name.clone(),
            desc: task.desc.clone().unwrap_or_default(),
            platforms: if task.platforms.is_empty() {
                "all".to_string()
            } else {
                task.platforms.join(",")
            },
            deps: task.deps.join(", "),
            applies: applies(task, &host)?,
        });
    }
    Ok(rows)
}

/// Print task rows in the same column layout as the target list.
pub(crate) fn print_rows(rows: &[TaskRow], painter: &Painter) {
    for row in rows {
        let mut tail = String::new();
        if !row.deps.is_empty() {
            tail.push_str(&format!(" -> {}", row.deps));
        }
        if !row.applies {
            tail.push_str("  (skipped on this host)");
        }
        println!(
            "  {:<20} {:<10} {}{}",
            painter.bold(&row.name),
            painter.dim(&row.platforms),
            row.desc,
            painter.dim(&tail)
        );
    }
}

/// `wbuild task --list`.
pub fn list(loaded: &LoadedConfig) -> Result<()> {
    let painter = Painter::new(util::use_color());
    let host = Host::detect();
    println!(
        "{} {} ({})",
        painter.bold(&loaded.config.project.name),
        painter.dim(&format!("v{}", loaded.config.project.version)),
        loaded.path.display()
    );
    println!();
    let rows = rows(loaded)?;
    if rows.is_empty() {
        println!("  no tasks declared; add a `[task.<name>]` table");
        return Ok(());
    }
    print_rows(&rows, &painter);
    println!();
    println!("  {} task(s) on {}", rows.len(), painter.dim(&host.label()));
    Ok(())
}

fn interpreter(line: &str, workdir: &Path, env: &BTreeMap<String, String>) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut cmd = Command::new("cmd");
        cmd.arg("/C");
        // `raw_arg` hands the line over verbatim; letting Rust quote it would
        // mangle embedded quotes, which `cmd` reads differently.
        cmd.raw_arg(line);
        cmd.current_dir(workdir);
        for (key, value) in env {
            cmd.env(key, value);
        }
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = Command::new("sh");
        cmd.arg("-c");
        cmd.arg(line);
        cmd.current_dir(workdir);
        for (key, value) in env {
            cmd.env(key, value);
        }
        cmd
    }
}

/// Run tasks sequentially, stopping at the first failure.
pub fn run(loaded: &LoadedConfig, req: &TaskRequest) -> Result<i32> {
    let host = Host::detect();
    let order = resolve(loaded, &req.names)?;
    let painter = Painter::new(util::use_color() && !req.quiet);

    for name in &req.names {
        let task = &loaded.config.task[name];
        if !applies(task, &host)? {
            println!(
                "{} task {} (platform {})",
                painter.dim("skipped"),
                painter.bold(name),
                painter.dim(&task.platforms.join(", "))
            );
        }
    }

    if order.is_empty() {
        if loaded.config.task.is_empty() {
            println!("no tasks declared; add a `[task.<name>]` table");
        } else if req.names.is_empty() {
            println!("no task applies to {}", host.label());
        } else {
            println!("nothing to run on {}", host.label());
        }
        return Ok(0);
    }

    if !req.quiet {
        println!(
            "WBuild {}  |  tasks  |  {} task(s)  |  {}",
            env!("CARGO_PKG_VERSION"),
            order.len(),
            host.label()
        );
    }

    let started = Instant::now();
    for (index, name) in order.iter().enumerate() {
        let task = &loaded.config.task[name];
        println!();
        match task
            .desc
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty())
        {
            Some(desc) => println!(
                "[{}/{}] {} {}",
                index + 1,
                order.len(),
                painter.bold(name),
                painter.dim(desc)
            ),
            None => println!("[{}/{}] {}", index + 1, order.len(), painter.bold(name)),
        }

        let vars = Interpolator::new(loaded, task, &req.args);
        let mut env: BTreeMap<String, String> = loaded.config.env.clone();
        env.extend(task.env.clone());

        for line in &task.cmd.0 {
            if line.trim().is_empty() {
                continue;
            }
            let line = vars
                .expand(line)
                .with_context(|| format!("task `{name}`: cannot expand command"))?;
            println!("      {} {}", painter.dim("$"), line);
            if req.dry_run {
                continue;
            }
            let status = interpreter(&line, &loaded.root, &env)
                .status()
                .with_context(|| format!("task `{name}`: cannot run `{line}`"))?;
            if !status.success() {
                let code = status.code().unwrap_or(1);
                eprintln!();
                eprintln!(
                    "{} task `{}` failed with exit code {}",
                    painter.red("error:"),
                    painter.bold(name),
                    code
                );
                return Ok(code);
            }
        }
    }

    println!();
    if req.dry_run {
        println!("{} {} task(s)", painter.dim("would run"), order.len());
    } else {
        println!(
            "{} {} task(s) in {}",
            painter.green("Finished"),
            order.len(),
            util::format_duration(started.elapsed())
        );
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(os: &str, arch: &str) -> Host {
        Host::new(os, arch)
    }

    fn task(platforms: &[&str]) -> Task {
        Task {
            platforms: platforms.iter().map(|p| p.to_string()).collect(),
            ..Task::default()
        }
    }

    #[test]
    fn platform_aliases_normalize() {
        assert_eq!(normalize_os("Darwin"), "macos");
        assert_eq!(normalize_os("WIN32"), "windows");
        assert_eq!(normalize_arch("x86_64"), "amd64");
        assert_eq!(normalize_arch("64"), "amd64");
        assert_eq!(normalize_arch("aarch64"), "arm64");
    }

    #[test]
    fn empty_platforms_apply_everywhere() {
        assert!(applies(&task(&[]), &host("linux", "amd64")).unwrap());
    }

    #[test]
    fn os_arch_and_unix_filters() {
        let windows = task(&["windows"]);
        assert!(applies(&windows, &host("windows", "amd64")).unwrap());
        assert!(!applies(&windows, &host("linux", "amd64")).unwrap());

        let unix = task(&["unix"]);
        assert!(applies(&unix, &host("linux", "amd64")).unwrap());
        assert!(applies(&unix, &host("macos", "arm64")).unwrap());
        assert!(!applies(&unix, &host("windows", "amd64")).unwrap());

        let pinned = task(&["linux/arm64"]);
        assert!(applies(&pinned, &host("linux", "arm64")).unwrap());
        assert!(!applies(&pinned, &host("linux", "amd64")).unwrap());

        assert!(applies(&task(&["default"]), &host("windows", "amd64")).unwrap());
        assert!(applies(&task(&["*"]), &host("linux", "386")).unwrap());
    }

    #[test]
    fn unknown_platform_tokens_are_rejected() {
        assert!(PlatformSpec::parse("plan9").is_err());
        assert!(PlatformSpec::parse("linux/mips").is_err());
        assert!(PlatformSpec::parse("linux/").is_ok());
        assert!(PlatformSpec::parse("").is_err());
    }

    fn expand(text: &str, vars: &[(&str, &str)]) -> Result<String> {
        let mut map = BTreeMap::new();
        for (key, value) in vars {
            map.insert(key.to_string(), value.to_string());
        }
        Interpolator { vars: map }.expand(text)
    }

    #[test]
    fn interpolation_forms() {
        let vars = [("NAME", "world"), ("A1", "x")];
        assert_eq!(expand("hi $NAME", &vars).unwrap(), "hi world");
        assert_eq!(expand("hi ${NAME}!", &vars).unwrap(), "hi world!");
        assert_eq!(
            expand("$A1_", &vars).unwrap_err().to_string(),
            "undefined variable `$A1_` (write `$$` for a literal `$`)"
        );
        assert_eq!(expand("${NAME}-${A1}", &vars).unwrap(), "world-x");
    }

    #[test]
    fn interpolation_escapes_and_literals() {
        let vars = [("NAME", "world")];
        assert_eq!(expand("$$NAME", &vars).unwrap(), "$NAME");
        assert_eq!(expand("cost $$5", &vars).unwrap(), "cost $5");
        // A `$` that cannot start a name is left alone for the shell.
        assert_eq!(
            expand("awk '{print $1}'", &vars).unwrap(),
            "awk '{print $1}'"
        );
        assert_eq!(expand("$", &vars).unwrap(), "$");
    }

    #[test]
    fn interpolation_rejects_bad_references() {
        assert!(expand("${NAME", &[]).is_err());
        assert!(expand("${}", &[]).is_err());
        assert!(expand("$MISSING", &[]).is_err());
    }

    #[test]
    fn arg_joining_quotes_spaces() {
        assert_eq!(join_args(&[]), "");
        assert_eq!(
            join_args(&["a".into(), "b c".into()]),
            "a \"b c\"".to_string()
        );
    }

    #[test]
    fn identifiers() {
        assert!(is_identifier("OS"));
        assert!(is_identifier("_x1"));
        assert!(!is_identifier("1x"));
        assert!(!is_identifier(""));
        assert!(!is_identifier("a-b"));
    }

    #[test]
    fn edit_distance_basics() {
        assert_eq!(edit_distance("fmt", "fmt"), 0);
        assert_eq!(edit_distance("fnt", "fmt"), 1);
    }
}
