# 示例集

本页给出常见场景的 `wbuild.toml` 配置。所有路径均相对项目根目录。

## C 可执行程序

```toml
[project]
name = "hello"

[target.app]
kind = "exe"
sources = ["src/**/*.c"]
include = ["include"]
```

构建后产物位于 `build/debug/app.exe`（Windows）或 `build/debug/app`（类 Unix）。

## C++ 程序

```toml
[target.app]
kind = "exe"
sources = ["src/**/*.cpp"]
include = ["include"]
cxx_std = "17"
cxxflags = ["-Wall", "-Wextra", "-std=c++17"]
```

## 汇编（NASM）

```toml
[target.boot]
kind = "object"
sources = ["boot/start.nasm"]
asm_format = "bin"
output = "start.bin"

[target.app]
kind = "exe"
sources = ["src/main.c"]
links = ["boot"]
```

## 通过 rustc 构建 Rust crate

```toml
[target.app]
kind = "rust"
sources = ["src/main.rs"]
edition = "2021"
crate_type = "bin"
rustflags = ["-C", "link-arg=-s"]
```

`crate_type` 为空或 `"bin"` 时目标可被 `wbuild run` 直接执行。

## 通过 Cargo 构建

```toml
[target.app]
kind = "cargo"
manifest = "Cargo.toml"
features = ["default"]
cargo_args = ["--release"]
```

## 多目标与库依赖

```toml
[target.core]
kind = "staticlib"
sources = ["core/**/*.c"]
include = ["core/include"]

[target.app]
kind = "exe"
sources = ["src/**/*.c"]
include = ["include"]
links = ["core"]
```

`links` 声明的目标会先于当前目标构建，并参与链接。静态库目标上写的 `libs` / `lib_dirs` 会随 `links` 传递给链接它的目标，所以公共依赖只写一次即可。

## 自定义步骤（codegen 等）

```toml
[target.gen]
kind = "custom"
program = "tool"
args = ["--in", "a.txt", "--out", "gen/b.c"]
inputs = ["a.txt"]
outputs = ["gen/b.c", "gen/b.h"]
workdir = "sub"
stdout = "out/log.txt"
env = { FOO = "bar" }

[target.app]
kind = "exe"
sources = ["src/main.c", "gen/b.c"]
links = ["gen"]
```

- `program` 为必填；
- 至少需要一个 `outputs` 或 `stdout`；
- 首个 `outputs` 为主产物，其余作为额外产物；
- `links` 可让其它目标依赖此自定义步骤的产物。

## 多产物与交叉编译

```toml
[toolchain.musl]
compiler = "musl-gcc"
target = "x86_64-linux-musl"

[target.app]
sources = ["src/main.c"]
toolchain = "musl"
workdir = "sub"
stdout = "out/log.txt"
asm_format = "bin"
```

## 测试目标

```toml
[target.core]
kind = "staticlib"
sources = ["core/*.c"]

[target.app_tests]
kind = "exe"
sources = ["tests/*.c"]
links = ["core"]
test = true
```

```console
$ wbuild test
test app_tests (build/debug/app_tests)
  ok
all 1 test target(s) passed
```

没有标记任何 `test = true` 时，`wbuild test` 会报错并退出码 `1`。

## 任务：格式化、打包、部署

构建目标只管编译，其余用 `[task.<name>]` 声明。任务命令通过平台 shell 执行，不进缓存，每次调用都会重跑。

```toml
[vars]
PREFIX = "dist"

[task.fmt]
desc = "格式化源码"
cmd = "clang-format -i src/*.c"

[task.package]
desc = "打包发布产物"
deps = ["fmt"]
cmd = [
  "wbuild build -p release",
  "mkdir -p $PREFIX",
  "cp build/release/app $PREFIX/",
]
```

```console
$ wbuild task package
```

## 任务：按平台分支

同一个任务在不同系统上执行不同命令，用 `platforms` 过滤把命令分开写：

```toml
[task.package]
platforms = ["windows"]
cmd = ["wbuild build -p release", "copy build\\release\\app.exe dist\\"]

[task.package-unix]
platforms = ["unix"]
cmd = ["wbuild build -p release", "mkdir -p dist && cp build/release/app dist/"]

[task.dist]
desc = "所有平台通用的打包入口"
deps = ["package", "package-unix"]
```

在 Windows 上 `package-unix` 被跳过，在 Linux/macOS 上 `package` 被跳过——`deps` 允许指向会跳过的任务，它只是不执行。

## 任务：转发参数

```toml
[task.gen]
desc = "调用代码生成器并透传参数"
cmd = "codegen $ARGS"
```

```console
wbuild task gen -- --in spec.yaml --out gen/bindings.c
```

`$ARGS` 会把 `--` 之后的参数按顺序拼接（含空格的参数自动加双引号）；`$$` 可写出字面量 `$`。

## 启用优化与 LTO（release profile）

```toml
[build]
profile = "release"

[profiles.release]
opt = 3
lto = true
debug = false
defines = ["NDEBUG"]
```

也可单次命令行覆盖：

```console
wbuild build -p release
```

## 完成示例（多语言混合项目）

```toml
[project]
name = "demo"
version = "0.1.0"
out_dir = "build"

[build]
profile = "debug"
jobs = 0
cache = true

[target.core]
kind = "staticlib"
sources = ["core/**/*.c"]
include = ["core/include"]

[target.asm]
kind = "object"
sources = ["boot/start.nasm"]
asm_format = "elf64"
output = "start.o"

[target.app]
kind = "exe"
sources = ["src/**/*.c", "src/**/*.cpp"]
include = ["include"]
links = ["core", "asm"]
cflags = ["-Wall"]
cxxflags = ["-std=c++17"]

[target.gen]
kind = "custom"
program = "codegen"
args = ["--in", "spec.yaml", "--out", "gen/bindings.c"]
inputs = ["spec.yaml"]
outputs = ["gen/bindings.c"]

[target.app_tests]
kind = "exe"
sources = ["tests/*.c"]
links = ["core"]
test = true

[profiles.release]
opt = 3
lto = true
defines = ["NDEBUG"]

[toolchain.musl]
compiler = "musl-gcc"
target = "x86_64-linux-musl"
```
