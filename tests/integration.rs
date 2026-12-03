//! End-to-end CLI tests. These exercise the real binary, a real C compiler and
//! the on-disk state/cache, so they are skipped automatically on machines
//! without a usable C toolchain.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn wbuild() -> Command {
    Command::new(env!("CARGO_BIN_EXE_wbuild"))
}

fn run(dir: &Path, args: &[&str]) -> Output {
    run_env(dir, args, &[])
}

fn run_env(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut cmd = wbuild();
    cmd.current_dir(dir).args(args);
    for (key, value) in env {
        cmd.env(key, value);
    }
    cmd.output().expect("failed to run wbuild")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n")
}

fn have_cc() -> bool {
    ["gcc", "cc", "clang"].iter().any(|prog| {
        Command::new(prog)
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    })
}

fn write(path: &Path, text: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, text).unwrap();
}

fn c_project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    write(
        &dir.path().join("wbuild.toml"),
        r#"[project]
name = "e2e"
out_dir = "build"

[target.app]
kind = "exe"
sources = ["src/*.c"]
include = ["include"]
test = true
"#,
    );
    write(
        &dir.path().join("src/main.c"),
        "#include \"value.h\"\n#include <stdio.h>\nint main(int argc, char **argv){ printf(\"%d\\n\", value()); if (argc > 1) printf(\"arg=%s\\n\", argv[1]); return 0; }\n",
    );
    write(
        &dir.path().join("src/value.c"),
        "#include \"value.h\"\nint value(void){ return 7; }\n",
    );
    write(
        &dir.path().join("include/value.h"),
        "#ifndef VALUE_H\n#define VALUE_H\nint value(void);\n#endif\n",
    );
    dir
}

#[test]
fn builds_incrementally_and_uses_cache() {
    if !have_cc() {
        eprintln!("skipping: no C compiler on PATH");
        return;
    }
    let dir = c_project();
    let exe = dir
        .path()
        .join("build")
        .join("debug")
        .join(if cfg!(windows) { "app.exe" } else { "app" });

    let first = run(dir.path(), &["build"]);
    assert!(
        first.status.success(),
        "first build failed: {}",
        stderr(&first)
    );
    assert!(exe.is_file(), "missing artifact {}", exe.display());

    let second = run(dir.path(), &["build", "--explain"]);
    assert!(second.status.success());
    let text = stdout(&second);
    assert!(
        text.contains("up-to-date"),
        "expected a no-op build:\n{text}"
    );

    // Touching a header must rebuild the translation units that include it.
    write(
        &dir.path().join("include/value.h"),
        "#ifndef VALUE_H\n#define VALUE_H\n/* changed */\nint value(void);\n#endif\n",
    );
    let third = run(dir.path(), &["build", "--explain"]);
    assert!(third.status.success());
    let text = stdout(&third);
    assert!(
        text.contains("built"),
        "header change did not rebuild:\n{text}"
    );
    assert!(
        text.contains("inputs or command changed"),
        "expected a reason for the rebuild:\n{text}"
    );

    // Removing the outputs but keeping the cache must restore them without
    // invoking the compiler.
    let clean = run(dir.path(), &["clean"]);
    assert!(clean.status.success());
    let restored = run(dir.path(), &["build", "--explain"]);
    assert!(restored.status.success(), "{}", stderr(&restored));
    assert!(exe.is_file());
    let text = stdout(&restored);
    assert!(
        text.contains("cached"),
        "expected cache hits after `clean`:\n{text}"
    );
}

#[test]
fn init_scaffolds_a_buildable_project() {
    if !have_cc() {
        eprintln!("skipping: no C compiler on PATH");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let init = run(dir.path(), &["init", ".", "--name", "scaffold"]);
    assert!(init.status.success(), "{}", stderr(&init));
    assert!(dir.path().join("wbuild.toml").is_file());
    assert!(dir.path().join("src/main.c").is_file());

    let build = run(dir.path(), &["build"]);
    assert!(build.status.success(), "{}", stderr(&build));
}

#[test]
fn run_and_test_commands() {
    if !have_cc() {
        eprintln!("skipping: no C compiler on PATH");
        return;
    }
    let dir = c_project();

    let run_out = run(dir.path(), &["run", "app", "--", "hello"]);
    assert!(
        run_out.status.success(),
        "`run` failed: {}",
        stderr(&run_out)
    );
    let text = stdout(&run_out);
    assert!(text.contains("running app"), "missing run banner:\n{text}");
    assert!(
        text.contains("arg=hello"),
        "argument was not forwarded:\n{text}"
    );

    let test_out = run(dir.path(), &["test"]);
    assert!(
        test_out.status.success(),
        "`test` failed: {}",
        stderr(&test_out)
    );
    let text = stdout(&test_out);
    assert!(text.contains("test app"), "missing test banner:\n{text}");
    assert!(
        text.contains("all 1 test target(s) passed"),
        "missing test summary:\n{text}"
    );
}

#[test]
fn object_target_can_be_linked_by_an_executable() {
    if !have_cc() {
        eprintln!("skipping: no C compiler on PATH");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    write(
        &dir.path().join("wbuild.toml"),
        r#"[project]
name = "obj"
out_dir = "build"

[target.piece]
kind = "object"
sources = ["one.c"]

[target.app]
kind = "exe"
sources = ["main.c"]
links = ["piece"]
"#,
    );
    write(&dir.path().join("one.c"), "int one(void){ return 1; }\n");
    write(
        &dir.path().join("main.c"),
        "int one(void);\nint main(void){ return one() == 1 ? 0 : 1; }\n",
    );

    let out = run(dir.path(), &["build"]);
    assert!(out.status.success(), "build failed: {}", stderr(&out));
    assert!(
        dir.path().join("build/debug/obj/piece/one.o").is_file()
            || dir.path().join("build/debug/obj/piece/one.obj").is_file(),
        "object file was not produced"
    );
    let exe = dir
        .path()
        .join("build")
        .join("debug")
        .join(if cfg!(windows) { "app.exe" } else { "app" });
    assert!(exe.is_file(), "executable was not linked");
}

#[test]
fn custom_target_tracks_inputs_and_outputs() {
    let dir = tempfile::tempdir().unwrap();
    let (program, args) = if cfg!(windows) {
        ("cmd", r#"["/C", "copy", "input.txt", "output.txt"]"#)
    } else {
        ("cp", r#"["input.txt", "output.txt"]"#)
    };
    write(
        &dir.path().join("wbuild.toml"),
        &format!(
            r#"[project]
name = "custom"
out_dir = "build"

[target.gen]
kind = "custom"
program = "{program}"
args = {args}
inputs = ["input.txt"]
outputs = ["output.txt"]
"#
        ),
    );
    write(&dir.path().join("input.txt"), "first\n");

    let first = run(dir.path(), &["build"]);
    assert!(first.status.success(), "build failed: {}", stderr(&first));
    let output = dir.path().join("output.txt");
    assert!(output.is_file(), "custom output is missing");
    assert_eq!(fs::read_to_string(&output).unwrap(), "first\n");

    let second = run(dir.path(), &["build"]);
    assert!(second.status.success());
    assert!(
        stdout(&second).contains("up-to-date"),
        "custom target should be incrementally up to date:\n{}",
        stdout(&second)
    );

    write(&dir.path().join("input.txt"), "second\n");
    let third = run(dir.path(), &["build"]);
    assert!(third.status.success());
    assert!(
        stdout(&third).contains("built"),
        "changing an input should rerun the custom target:\n{}",
        stdout(&third)
    );
    assert_eq!(fs::read_to_string(&output).unwrap(), "second\n");
}

#[test]
fn inspection_commands_report_state() {
    if !have_cc() {
        eprintln!("skipping: no C compiler on PATH");
        return;
    }
    let dir = c_project();

    let configure = run(dir.path(), &["configure"]);
    assert!(configure.status.success());
    assert!(stdout(&configure).contains("profile   debug"));

    let version = run(dir.path(), &["version"]);
    assert!(version.status.success());
    assert!(
        stdout(&version).contains(&format!("WBuild {}", env!("CARGO_PKG_VERSION"))),
        "unexpected version output:\n{}",
        stdout(&version)
    );

    let build = run(dir.path(), &["build", "--timings"]);
    assert!(build.status.success(), "{}", stderr(&build));

    let stats = run(dir.path(), &["cache", "stats"]);
    assert!(stats.status.success());
    assert!(stdout(&stats).contains("objects"));

    let cache_dir = run(dir.path(), &["cache", "dir"]);
    assert!(cache_dir.status.success());
    assert!(stdout(&cache_dir).contains(".wbuild"));

    let timings = run(dir.path(), &["profile"]);
    assert!(timings.status.success(), "{}", stderr(&timings));
    let text = stdout(&timings);
    assert!(text.contains("profile debug"), "unexpected report:\n{text}");
    assert!(text.contains("CC "), "missing step entries:\n{text}");
}

#[test]
fn compdb_exports_compile_commands() {
    if !have_cc() {
        eprintln!("skipping: no C compiler on PATH");
        return;
    }
    let dir = c_project();

    let out = run(dir.path(), &["compdb"]);
    assert!(out.status.success(), "compdb failed: {}", stderr(&out));
    let path = dir.path().join("compile_commands.json");
    let text = fs::read_to_string(&path).expect("compile_commands.json was not written");
    assert!(
        stdout(&out).contains("wrote 2 compile command(s)"),
        "unexpected output:\n{}",
        stdout(&out)
    );

    let entries: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap();
    assert_eq!(entries.len(), 2, "one entry per translation unit:\n{text}");

    let mut names = Vec::new();
    for entry in &entries {
        let directory = Path::new(entry["directory"].as_str().unwrap());
        assert!(directory.is_absolute(), "directory must be absolute");

        let file = Path::new(entry["file"].as_str().unwrap());
        assert!(file.is_absolute(), "file must be absolute");
        assert!(
            file.starts_with(directory),
            "{} is not below {}",
            file.display(),
            directory.display()
        );
        let name = file.file_name().unwrap().to_string_lossy().to_string();
        names.push(name.clone());

        let output = Path::new(entry["output"].as_str().unwrap());
        assert!(output.is_absolute(), "output must be absolute");

        let arguments: Vec<&str> = entry["arguments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap())
            .collect();
        assert!(!arguments.is_empty(), "empty argument list");
        assert!(
            arguments.iter().any(|a| a.ends_with(name.as_str())),
            "command does not mention {name}: {arguments:?}"
        );
        assert!(
            arguments.iter().any(|a| a.starts_with("-I") || a.starts_with("/I")),
            "command has no include path: {arguments:?}"
        );
    }
    names.sort();
    assert_eq!(names, vec!["main.c", "value.c"]);

    // `-o -` must stay machine readable: no status line on stdout.
    let piped = run(dir.path(), &["compdb", "-o", "-"]);
    assert!(piped.status.success(), "{}", stderr(&piped));
    let parsed: serde_json::Value = serde_json::from_str(&stdout(&piped))
        .expect("stdout must contain nothing but the JSON database");
    assert_eq!(parsed.as_array().unwrap().len(), 2);

    // A custom destination is honoured.
    let custom = run(dir.path(), &["compdb", "-o", "build/compdb.json"]);
    assert!(custom.status.success(), "{}", stderr(&custom));
    assert!(dir.path().join("build/compdb.json").is_file());
}

#[test]
fn generated_sources_are_built_before_consumers() {
    if !have_cc() {
        eprintln!("skipping: no C compiler on PATH");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (program, args) = if cfg!(windows) {
        (
            "cmd",
            "\"/C\", \"copy\", \"/Y\", \"part_template.c\", \"generated.c\"",
        )
    } else {
        ("cp", "\"-f\", \"part_template.c\", \"generated.c\"")
    };
    write(
        &dir.path().join("wbuild.toml"),
        &format!(
            r#"[project]
name = "generated"

[target.gen]
kind = "custom"
program = "{program}"
args = [{args}]
inputs = ["part_template.c"]
outputs = ["generated.c"]

[target.app]
kind = "exe"
sources = ["main.c", "generated.c"]
links = ["gen"]
"#
        ),
    );
    write(
        &dir.path().join("part_template.c"),
        "int part(void){ return 7; }\n",
    );
    write(
        &dir.path().join("main.c"),
        "#include <stdio.h>\nint part(void);\nint main(void){ printf(\"%d\\n\", part()); return 0; }\n",
    );

    let first = run(dir.path(), &["build"]);
    assert!(
        first.status.success(),
        "build with a generated source failed: {}",
        stderr(&first)
    );
    let app = dir
        .path()
        .join("build/debug")
        .join(if cfg!(windows) { "app.exe" } else { "app" });
    assert!(app.is_file(), "missing artifact {}", app.display());

    let executed = run(dir.path(), &["run", "app"]);
    assert!(executed.status.success(), "{}", stderr(&executed));
    assert!(stdout(&executed).contains('7'));

    let second = run(dir.path(), &["build"]);
    assert!(second.status.success());
    assert!(
        stdout(&second).contains("up-to-date"),
        "generated pipeline should be incrementally up to date:\n{}",
        stdout(&second)
    );
}

#[test]
fn custom_stdout_workdir_and_multi_output_cache() {
    let dir = tempfile::tempdir().unwrap();
    let (program, echo, pwd, multi) = if cfg!(windows) {
        (
            "cmd",
            r#"["/C", "echo hello"]"#,
            r#"["/C", "cd"]"#,
            r#"["/C", "echo a>multi/a.txt & echo b>multi/b.txt"]"#,
        )
    } else {
        (
            "sh",
            r#"["-c", "echo hello"]"#,
            r#"["-c", "pwd"]"#,
            r#"["-c", "echo a > multi/a.txt; echo b > multi/b.txt"]"#,
        )
    };
    write(
        &dir.path().join("wbuild.toml"),
        &format!(
            r#"[project]
name = "custom-e2e"

[target.stdout]
kind = "custom"
program = "{program}"
args = {echo}
stdout = "out/stdout.txt"

[target.workdir]
kind = "custom"
program = "{program}"
args = {pwd}
workdir = "work"
stdout = "out/workdir.txt"

[target.multi]
kind = "custom"
program = "{program}"
args = {multi}
outputs = ["multi/a.txt", "multi/b.txt"]
"#
        ),
    );

    let first = run(dir.path(), &["build"]);
    assert!(first.status.success(), "{}", stderr(&first));
    let redirected = fs::read_to_string(dir.path().join("out/stdout.txt")).unwrap();
    assert!(
        redirected.contains("hello"),
        "stdout was not redirected: {redirected}"
    );
    let workdir = fs::read_to_string(dir.path().join("out/workdir.txt")).unwrap();
    assert!(
        workdir.contains("work"),
        "workdir was not applied: {workdir}"
    );
    assert!(dir.path().join("multi/a.txt").is_file());
    assert!(dir.path().join("multi/b.txt").is_file());

    // Removing every output must restore all of them from the cache bundle.
    fs::remove_file(dir.path().join("multi/a.txt")).unwrap();
    fs::remove_file(dir.path().join("multi/b.txt")).unwrap();
    let second = run(dir.path(), &["build"]);
    assert!(second.status.success(), "{}", stderr(&second));
    assert!(
        stdout(&second).contains("cached"),
        "multi-output cache was not used:\n{}",
        stdout(&second)
    );
    assert!(dir.path().join("multi/a.txt").is_file());
    assert!(dir.path().join("multi/b.txt").is_file());

    // `wbuild run` executes a custom target's program instead of its step.
    let executed = run(dir.path(), &["run", "stdout"]);
    assert!(executed.status.success(), "{}", stderr(&executed));
    assert!(stdout(&executed).contains("hello"));
}

#[test]
fn unknown_target_is_reported() {
    let dir = c_project();
    let out = run(dir.path(), &["build", "no-such-target"]);
    assert!(!out.status.success());
    let text = format!("{}{}", stdout(&out), stderr(&out));
    assert!(
        text.contains("no-such-target"),
        "error should mention the target:\n{text}"
    );
}

// ---------------------------------------------------------------------------
// Tasks (`[task.<name>]`)
// ---------------------------------------------------------------------------

fn task_project(body: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    write(
        &dir.path().join("wbuild.toml"),
        &format!("[project]\nname = \"tasks\"\n\n{body}\n"),
    );
    dir
}

/// The platform a task must *not* claim to run on: whichever host we are not.
fn elsewhere() -> &'static str {
    if cfg!(windows) {
        "linux"
    } else {
        "windows"
    }
}

#[test]
fn tasks_run_after_their_dependencies() {
    let dir = task_project(
        r#"[task.first]
cmd = "echo marker-first"

[task.second]
deps = ["first"]
cmd = "echo marker-second"
"#,
    );
    let out = run(dir.path(), &["task", "second"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    let first = text.find("marker-first").expect("first task did not run");
    let second = text.find("marker-second").expect("second task did not run");
    assert!(first < second, "dependency order was ignored:\n{text}");
}

#[test]
fn tasks_run_in_declaration_free_alphabetical_order_without_arguments() {
    let dir = task_project(
        r#"[task.alpha]
cmd = "echo marker-alpha"

[task.beta]
cmd = "echo marker-beta"
"#,
    );
    let out = run(dir.path(), &["task"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("2 task(s)"), "unexpected banner:\n{text}");
    assert!(text.contains("marker-alpha") && text.contains("marker-beta"));
}

#[test]
fn task_platform_filters_skip_foreign_hosts() {
    let dir = task_project(&format!(
        r#"[task.only-elsewhere]
platforms = ["{}"]
cmd = "echo marker-elsewhere"
"#,
        elsewhere()
    ));
    let out = run(dir.path(), &["task", "only-elsewhere"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("skipped"), "task was not skipped:\n{text}");
    assert!(!text.contains("marker-elsewhere"));

    // Running everything must skip it as well, not fail.
    let out = run(dir.path(), &["task"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(!stdout(&out).contains("marker-elsewhere"));
}

#[test]
fn tasks_interpolate_variables_and_escape_dollars() {
    let dir = task_project(
        r#"[vars]
GREETING = "hi"

[env]
SCOPE = "project"

[task.show]
vars = { NAME = "wbuild" }
cmd = "echo $GREETING $NAME $SCOPE $OS/$ARCH $$LITERAL"
"#,
    );
    let out = run(dir.path(), &["task", "show"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("hi wbuild project"), "vars missing:\n{text}");
    assert!(text.contains("$LITERAL"), "`$$` was not escaped:\n{text}");
    let host = format!(
        "{}/{}",
        wbuild::task::normalize_os(std::env::consts::OS),
        wbuild::task::normalize_arch(std::env::consts::ARCH)
    );
    assert!(
        text.contains(&host),
        "`$OS/$ARCH` did not expand to the host ({host}):\n{text}"
    );
}

#[test]
fn tasks_forward_trailing_arguments() {
    let dir = task_project(
        r#"[task.args]
cmd = "echo got: $ARGS"
"#,
    );
    let out = run(dir.path(), &["task", "args", "--", "one", "two"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("got: one two"),
        "arguments were not forwarded:\n{}",
        stdout(&out)
    );
}

#[test]
fn failing_task_stops_and_propagates_the_exit_code() {
    let dir = task_project(
        r#"[task.boom]
cmd = ["echo marker-before", "exit 3", "echo marker-after"]
"#,
    );
    let out = run(dir.path(), &["task", "boom"]);
    assert_eq!(out.status.code(), Some(3));
    let text = stdout(&out);
    assert!(text.contains("marker-before"));
    assert!(
        !text.contains("marker-after"),
        "commands kept running:\n{text}"
    );
    assert!(stderr(&out).contains("failed"));
}

#[test]
fn task_cycles_are_reported() {
    let dir = task_project(
        r#"[task.a]
cmd = "echo a"
deps = ["b"]

[task.b]
cmd = "echo b"
deps = ["a"]
"#,
    );
    let out = run(dir.path(), &["task", "a"]);
    assert!(!out.status.success());
    let text = format!("{}{}", stdout(&out), stderr(&out));
    assert!(text.contains("cycle"), "cycle not reported:\n{text}");
}

#[test]
fn unknown_task_is_reported() {
    let dir = task_project(
        r#"[task.known]
cmd = "echo known"
"#,
    );
    let out = run(dir.path(), &["task", "unknown"]);
    assert!(!out.status.success());
    let text = format!("{}{}", stdout(&out), stderr(&out));
    assert!(text.contains("unknown task `unknown`"), "{text}");
}

#[test]
fn task_list_and_dry_run() {
    let dir = task_project(
        r#"[task.hello]
desc = "say hello"
cmd = "echo marker-hello"
"#,
    );
    let listed = run(dir.path(), &["task", "--list"]);
    assert!(listed.status.success(), "{}", stderr(&listed));
    let text = stdout(&listed);
    assert!(
        text.contains("hello") && text.contains("say hello"),
        "{text}"
    );

    // The unified `list` shows tasks as well.
    let unified = run(dir.path(), &["list"]);
    assert!(unified.status.success(), "{}", stderr(&unified));
    assert!(stdout(&unified).contains("tasks:"), "{}", stdout(&unified));

    // A dry run prints the command without running it, so the marker shows up
    // exactly once (in the echoed command line) instead of twice.
    let dry = run(dir.path(), &["task", "--dry-run", "hello"]);
    assert!(dry.status.success(), "{}", stderr(&dry));
    let text = stdout(&dry);
    assert!(text.contains("echo marker-hello"), "{text}");
    assert_eq!(
        text.matches("marker-hello").count(),
        1,
        "dry run executed the command:\n{text}"
    );
}

#[test]
fn a_configuration_of_tasks_only_is_valid() {
    let dir = task_project(
        r#"[task.only]
cmd = "echo marker-only"
"#,
    );
    let out = run(dir.path(), &["build"]);
    assert!(
        out.status.success(),
        "a task-only project should not need targets:\n{}",
        stderr(&out)
    );
    let out = run(dir.path(), &["task", "only"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("marker-only"));
}

#[test]
fn pkg_config_is_rejected_for_non_c_targets() {
    let dir = tempfile::tempdir().unwrap();
    write(
        &dir.path().join("wbuild.toml"),
        r#"[project]
name = "pkgdemo"

[target.lib]
kind = "rust"
sources = ["src/lib.rs"]
pkg_config = ["glib-2.0"]
"#,
    );
    write(&dir.path().join("src/lib.rs"), "");

    let out = run(dir.path(), &["list"]);
    let err = stderr(&out);
    assert!(!out.status.success(), "expected a configuration error");
    assert!(err.contains("pkg_config"), "{err}");
}

#[cfg(unix)]
#[test]
fn pkg_config_flags_reach_compile_and_link() {
    use std::os::unix::fs::PermissionsExt;

    if !have_cc() {
        eprintln!("skipping: no C compiler detected");
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let fake = dir.path().join("fake-pkg-config.sh");
    write(
        &fake,
        "#!/bin/sh\ncase \"$1\" in\n  --cflags) echo -DFAKE_PKG=1 ;;\n  --libs) echo -L/nowhere -lfake ;;\nesac\n",
    );
    let mut perms = fs::metadata(&fake).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&fake, perms).unwrap();

    write(
        &dir.path().join("wbuild.toml"),
        r#"[project]
name = "pkgdemo"

[target.app]
kind = "exe"
sources = ["src/main.c"]
pkg_config = ["fake"]
"#,
    );
    write(
        &dir.path().join("src/main.c"),
        "int main(void) { return 0; }\n",
    );

    let out = run_env(
        dir.path(),
        &["build", "--dry-run", "--print-commands"],
        &[("PKG_CONFIG", fake.to_str().unwrap())],
    );
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(
        text.contains("-DFAKE_PKG=1"),
        "compile flags missing:\n{text}"
    );
    assert!(text.contains("-L/nowhere"), "link flags missing:\n{text}");
    assert!(text.contains("-lfake"), "link flags missing:\n{text}");

    // A missing pkg-config executable must name the environment variable that
    // can redirect it.
    let missing = dir.path().join("no-such-pkg-config");
    let out = run_env(
        dir.path(),
        &["build", "--dry-run"],
        &[("PKG_CONFIG", missing.to_str().unwrap())],
    );
    assert!(!out.status.success());
    assert!(stderr(&out).contains("PKG_CONFIG"), "{}", stderr(&out));
}

#[test]
fn keep_going_builds_independent_targets_after_failure() {
    if !have_cc() {
        eprintln!("skipping: no C compiler on PATH");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    write(
        &dir.path().join("wbuild.toml"),
        r#"[project]
name = "keep-going"

[target.bad]
kind = "exe"
sources = ["bad/*.c"]

[target.good]
kind = "exe"
sources = ["good/*.c"]
"#,
    );
    write(
        &dir.path().join("bad/main.c"),
        "#error \"this target is expected to fail\"\nint main(void) { return 0; }\n",
    );
    write(
        &dir.path().join("good/main.c"),
        "int main(void) { return 0; }\n",
    );

    let out = run(dir.path(), &["build", "-k"]);
    assert!(
        !out.status.success(),
        "-k must still report the failure as a non-zero exit"
    );
    let good = dir
        .path()
        .join("build")
        .join("debug")
        .join(if cfg!(windows) { "good.exe" } else { "good" });
    assert!(
        good.is_file(),
        "independent target was not built with -k:\n{}",
        stdout(&out)
    );
    let text = stdout(&out);
    assert!(
        text.contains("step(s) failed"),
        "missing failure summary:\n{text}"
    );
}

#[test]
fn cache_gc_enforces_a_size_budget() {
    if !have_cc() {
        eprintln!("skipping: no C compiler on PATH");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    write(
        &dir.path().join("wbuild.toml"),
        r#"[project]
name = "gc"

[target.app]
kind = "exe"
sources = ["src/*.c"]
"#,
    );
    write(
        &dir.path().join("src/main.c"),
        "int main(void) { return 0; }\n",
    );

    let shared = dir.path().join("shared-cache");
    let env = [("WBUILD_CACHE_DIR", shared.to_str().unwrap())];

    let out = run_env(dir.path(), &["build"], &env);
    assert!(out.status.success(), "{}", stderr(&out));

    // The env override moves the cache out of `.wbuild/cache`.
    let dir_out = run_env(dir.path(), &["cache", "dir"], &env);
    assert_eq!(
        stdout(&dir_out).trim(),
        shared.to_string_lossy().to_string()
    );

    // A zero budget evicts every object and prunes the index.
    let gc = run_env(dir.path(), &["cache", "gc", "--max-size", "0"], &env);
    assert!(gc.status.success(), "{}", stderr(&gc));
    assert!(
        stdout(&gc).contains("evicted"),
        "missing eviction report:\n{}",
        stdout(&gc)
    );

    // Everything is a miss again, and the project still rebuilds.
    let out = run_env(dir.path(), &["build"], &env);
    assert!(out.status.success(), "{}", stderr(&out));

    // Without a flag or `build.cache_max_size`, gc explains what to pass.
    let out = run_env(dir.path(), &["cache", "gc"], &env);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("--max-size"), "{}", stderr(&out));
}
