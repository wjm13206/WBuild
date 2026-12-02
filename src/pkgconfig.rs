//! `pkg-config` integration: turn package names into compiler and linker flags.
//!
//! Every target may list `pkg_config = ["gtk+-3.0", ...]`; the planner asks
//! `pkg-config --cflags` for compile steps and `--libs` for link steps. The
//! `PKG_CONFIG` environment variable overrides the executable, which is the
//! usual way to point at a cross-compilation wrapper.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::util;

/// Flags reported by `pkg-config` for one target.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Flags {
    /// Flags for compile steps (`--cflags`).
    pub cflags: Vec<String>,
    /// Flags for link steps (`--libs`).
    pub libs: Vec<String>,
}

/// Query every package of one target, once per flag set.
pub fn query(packages: &[String]) -> Result<Flags> {
    if packages.is_empty() {
        return Ok(Flags::default());
    }
    let program = program();
    Ok(Flags {
        cflags: run(&program, "--cflags", packages)?,
        libs: run(&program, "--libs", packages)?,
    })
}

fn program() -> PathBuf {
    match std::env::var_os("PKG_CONFIG") {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => PathBuf::from("pkg-config"),
    }
}

fn run(program: &Path, flag: &str, packages: &[String]) -> Result<Vec<String>> {
    let mut args: Vec<&OsStr> = Vec::with_capacity(packages.len() + 1);
    args.push(OsStr::new(flag));
    args.extend(packages.iter().map(OsStr::new));
    let output = util::run_capture(program, &args, None).with_context(|| {
        format!(
            "cannot run `{}`; install pkg-config or set the PKG_CONFIG environment variable",
            program.display()
        )
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("no error output");
        bail!(
            "`{} {flag} {}` failed: {detail}",
            program.display(),
            packages.join(" ")
        );
    }
    Ok(split_flags(&String::from_utf8_lossy(&output.stdout)))
}

/// Split `pkg-config` output into an argument vector.
///
/// Words are separated by whitespace; single and double quotes group words
/// (`-DNAME="a b"`). A backslash escapes whitespace and quotes, which is how
/// `pkg-config` protects paths that contain spaces. Any other backslash is
/// kept literally so Windows paths such as `-IC:\sdk\include` survive.
pub fn split_flags(text: &str) -> Vec<String> {
    let mut flags = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        match quote {
            Some(open) if ch == open => quote = None,
            Some(_) => current.push(ch),
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !current.is_empty() {
                    flags.push(std::mem::take(&mut current));
                }
            }
            None if ch == '\\' => match chars.clone().next() {
                Some(next) if next.is_whitespace() || next == '"' || next == '\'' => {
                    current.push(next);
                    chars.next();
                }
                _ => current.push(ch),
            },
            None => current.push(ch),
        }
    }
    if !current.is_empty() {
        flags.push(current);
    }
    flags
}

#[cfg(test)]
mod tests {
    use super::split_flags;

    #[test]
    fn splits_on_whitespace() {
        assert_eq!(split_flags("  -I/a -DNAME=1\n"), ["-I/a", "-DNAME=1"]);
        assert_eq!(split_flags("-I/a\t-L/b -lz"), ["-I/a", "-L/b", "-lz"]);
    }

    #[test]
    fn quotes_group_words() {
        assert_eq!(
            split_flags("-I\"/opt/my sdk/include\" -DFOO=\"a b\""),
            ["-I/opt/my sdk/include", "-DFOO=a b"]
        );
        assert_eq!(split_flags("-DX='a b'"), ["-DX=a b"]);
    }

    #[test]
    fn backslash_escapes_spaces_only() {
        assert_eq!(split_flags("-I/a\\ b -DNAME"), ["-I/a b", "-DNAME"]);
        // Windows separators must not be swallowed.
        assert_eq!(
            split_flags(r"-IC:\sdk\include -LC:\sdk\lib"),
            [r"-IC:\sdk\include", r"-LC:\sdk\lib"]
        );
    }

    #[test]
    fn empty_output_has_no_flags() {
        assert!(split_flags("").is_empty());
        assert!(split_flags("  \n\t ").is_empty());
    }
}
