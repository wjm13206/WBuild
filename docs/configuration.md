# 配置参考

`wbuild.toml` 是项目的唯一配置文件。WBuild 会从当前目录**向上递归查找** `wbuild.toml`，找不到时报错：

> `could not find \`wbuild.toml\` in the current directory or any parent; run \`wbuild init\` to create one`

## 文件结构概览

```toml
[project]
name = "hello"
version = "0.1.0"
root = "."
out_dir = "build"
description = ""

[build]
profile = "debug"
jobs = 0          # 0 = 自动（可用 CPU 数）
cache = true
state_dir = ".wbuild"
timings = false

[compiler]
cc = "auto"
cxx = "auto"
rustc = "auto"
asm = "auto"
ar = "auto"
linker = "auto"
target = ""
sysroot = ""
extra_paths = []
defines = []
include = []
cflags = []
cxxflags = []
asmflags = []
rustflags = []
ldflags = []

[toolchain.<name>]
compiler = "..."
cc = "..."
cxx = "..."
rustc = "..."
asm = "..."
ar = "..."
linker = "..."
target = ""
sysroot = ""
extra_paths = []

[profiles.<name>]
extends = "debug"
opt = 0
debug = true
lto = false
defines = []
cflags = []
cxxflags = []
asmflags = []
rustflags = []
ldflags = []

[target.<name>]
kind = "exe"
sources = []
exclude = []
include = []
defines = []
cflags = []
cxxflags = []
asmflags = []
rustflags = []
ldflags = []
links = []
libs = []
lib_dirs = []
cxx_std = null
output = null
target = null
toolchain = null
compiler = null
cc = null
cxx = null
asm = null
ar = null
linker = null
workdir = null
stdout = null
asm_format = null
env = {}
edition = null
crate_type = null
manifest = null
features = []
cargo_args = []
program = null
args = []
inputs = []
outputs = []
test = false

[vars]
<NAME> = "value"

[env]
<NAME> = "value"

[task.<name>]
desc = null
cmd = []
deps = []
platforms = []
vars = {}
env = {}
```

字段以 `?` 标注为**可选**，其余视语义拥有默认值。数组字段缺省为空；布尔字段缺省见各节。

---

## [project]

| 字段 | 类型 | 默认 | 说明 |
| --- | --- | --- | --- |
| `name` | `string` | (必填) | 项目名称，也用于 banner 与产物命名 |
| `version` | `string` | `"0.1.0"` | 项目版本 |
| `root` | `string` | `"."` | 项目根目录；源码路径相对此目录解析 |
| `out_dir` | `string` | `"build"` | 构造物输出目录（相对根目录） |
| `description` | `string` | `""` | 项目描述，`wbuild list`/`configure` 中显示 |

## [build]

| 字段 | 类型 | 默认 | 说明 |
| --- | --- | --- | --- |
| `profile` | `string` | `"debug"` | 使用的 profile 名称 |
| `jobs` | `integer` | `0` | 并发步骤数；`0` 表示按可用 CPU 自动选择 |
| `cache` | `bool` | `true` | 是否启用内容寻址缓存 |
| `state_dir` | `string` | `".wbuild"` | 状态文件与缓存根目录（相对根目录） |
| `cache_dir` | `string` | `""` | 覆盖缓存根目录（相对根目录）；空表示 `<state_dir>/cache`。`WBUILD_CACHE_DIR` 优先级更高 |
| `cache_max_size` | `string` | `""` | `wbuild cache gc` 的默认预算，如 `"5G"`；空表示必须显式传 `--max-size` |
| `timings` | `bool` | `false` | 每次构建是否写入 `.wbuild/timings.json` |

`jobs` 的最终生效顺序：CLI `-j/--jobs` > `wbuild.toml` 的 `build.jobs` > 可用 CPU 数。

把 `cache_dir` 指向共享目录（或在环境里设 `WBUILD_CACHE_DIR`）可让同一台机器上的多个 checkout 复用缓存对象；缓存与目标路径无关，因此可用于 worktree/CI 预热。命中时恢复优先使用硬链接，跨文件系统时自动回退为复制。

## [compiler]

全局工具链，可被 `[toolchain.<name>]` 预设与目标级 `compiler`/`cc`/`cxx` 等字段覆盖。

| 字段 | 类型 | 默认 | 说明 |
| --- | --- | --- | --- |
| `cc` / `cxx` / `rustc` / `asm` / `ar` / `linker` | `string` | `"auto"` | 可执行文件名或路径；`"auto"` 表示自动探测 |
| `target` | `string` | `""` | 目标三元组（交叉编译） |
| `sysroot` | `string` | `""` | 系统根目录 |
| `extra_paths` | `array[string]` | `[]` | 额外查找工具链的目录 |
| `defines` | `array[string]` | `[]` | 全局预处理宏定义 |
| `include` | `array[string]` | `[]` | 全局头文件搜索路径 |
| `cflags` / `cxxflags` / `asmflags` / `rustflags` / `ldflags` | `array[string]` | `[]` | 各语言/链接阶段的额外标志 |

## [toolchain.<name>]

命名工具链预设，可被 `[target.<name>] toolchain = "..."` 引用。字段与 `[compiler]` 相同，且均可选。

示例（musl 交叉编译）：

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

## [profiles.<name>]

Profile 支持**单向继承**：`extends` 引用另一个 profile，子 profile 的字段会覆盖父 profile。

- 继承链最长 **32 层**，超出时报 `profile inheritance is too deep at \`{name}\``；
- 出现环形继承时报 `profile inheritance cycle: ...`。

内置 profile（不可删除）：

| 名称 | opt | debug | lto | defines |
| --- | --- | --- | --- | --- |
| `debug` | `O0` | `true` | `false` | — |
| `release` | `O2` | `false` | `false` | `["NDEBUG"]` |

| 字段 | 类型 | 默认 | 说明 |
| --- | --- | --- | --- |
| `extends` | `string` | — | 继承的父 profile 名 |
| `opt` | `string` | `0`（debug）/ `2`（release） | 优化等级：`0`, `1`, `2`, `3`, `s`, `z` |
| `debug` | `bool` | `true`（debug）/ `false`（release） | 是否生成调试信息 |
| `lto` | `bool` | `false` | 是否启用链接时优化 |
| `defines` | `array[string]` | `[]` | 该 profile 下追加的预处理宏 |
| `cflags` / `cxxflags` / `asmflags` / `rustflags` / `ldflags` | `array[string]` | `[]` | 该 profile 下追加的标志 |

继承示例：

```toml
[profiles.sanitize]
extends = "debug"
cflags = ["-fsanitize=address"]
```

## [target.<name>]

每个 `[target.<name>]` 表定义一个构建目标。`kind` 决定目标类型，其余字段按类型生效。

### kind 枚举

| 值 | 说明 |
| --- | --- |
| `exe` | 可执行程序（默认） |
| `staticlib` | 静态库 |
| `sharedlib` | 共享库（DLL/.so） |
| `object` | 单一目标文件 |
| `rust` | 通过 `rustc` 构建的 Rust crate |
| `cargo` | 通过 `cargo` 构建 |
| `custom` | 运行自定义命令（需 `program` 及至少一个 `outputs` 或 `stdout`） |

### 通用字段

| 字段 | 类型 | 默认 | 说明 |
| --- | --- | --- | --- |
| `kind` | `string` | `"exe"` | 目标种类 |
| `sources` | `array[string]` | `[]` | 源码 glob 列表（相对根目录） |
| `exclude` | `array[string]` | `[]` | 从 `sources` 中排除的 glob |
| `include` | `array[string]` | `[]` | 头文件搜索路径（相对根目录） |
| `defines` | `array[string]` | `[]` | 预处理宏定义 |
| `cflags` / `cxxflags` / `asmflags` / `rustflags` / `ldflags` | `array[string]` | `[]` | 目标级标志 |
| `links` | `array[string]` | `[]` | 依赖的其他 WBuild 目标名称 |
| `libs` | `array[string]` | `[]` | 系统库，如 `["m", "pthread"]`；写在 `staticlib` 上会传递给消费者 |
| `lib_dirs` | `array[string]` | `[]` | 库搜索目录；写在 `staticlib` 上会传递给消费者 |
| `pkg_config` | `array[string]` | `[]` | `pkg-config` 包名，编译加 `--cflags`、链接加 `--libs` |
| `cxx_std` | `string?` | `null` | C++ 标准，如 `"17"` |
| `output` | `string?` | `null` | 显式产物名称或路径 |
| `target` | `string?` | `null` | 每目标目标三元组覆盖 |
| `toolchain` | `string?` | `null` | 引用 `[toolchain.<name>]` |
| `compiler` / `cc` / `cxx` / `asm` / `ar` / `linker` | `string?` | `null` | 每目标工具覆盖 |
| `workdir` | `string?` | `null` | custom 步骤的工作目录，默认项目根 |
| `stdout` | `string?` | `null` | custom 步骤将标准输出重定向到该文件 |
| `asm_format` | `string?` | `null` | NASM 输出格式（`elf64`、`win64`、`macho64`、`bin` …） |
| `env` | `map[string,string]` | `{}` | 步骤执行时的环境变量 |
| `test` | `bool` | `false` | 标记为测试目标，`wbuild test` 会运行它 |

`pkg_config` 把包名交给 `pkg-config`：编译步骤追加 `--cflags` 的输出，链接步骤追加 `--libs` 的输出。结果会进入命令指纹，因此升级系统库后会自动重建。只支持 gcc/clang 工具链（MSVC 会直接报错），且只适用于 C/C++/object 目标；`staticlib` 只使用其中的编译标志。用环境变量 `PKG_CONFIG` 可以指定别的可执行文件，交叉编译时通常指向工具链自带的 wrapper。

`staticlib` 本身没有链接步骤，所以它声明的 `libs` / `lib_dirs` 会沿着 `links` 边传递给链接它的 `exe` / `sharedlib`（递归、去重，静态库排在它依赖的库之前）。因此公共依赖只需在库目标上写一次：

```toml
[target.core]
kind = "staticlib"
sources = ["core/*.c"]
libs = ["m", "pthread"]
lib_dirs = ["vendor/lib"]

[target.app]
kind = "exe"
sources = ["src/*.c"]
links = ["core"]   # 自动带上 -Lvendor/lib -lm -lpthread
```

`sharedlib` 的依赖已经打进动态库里，不会再向上传递；`pkg_config` 的 `--libs` 目前也不会传递（只作用于声明它的目标）。

```toml
[target.gui]
kind = "exe"
sources = ["src/*.c"]
pkg_config = ["gtk+-3.0", "libcurl"]
```

### 类型特有字段

| 字段 | 适用 kind | 说明 |
| --- | --- | --- |
| `edition` | `rust` | Rust edition |
| `crate_type` | `rust` | crate 类型，`None` 或 `"bin"` 可直接运行 |
| `manifest` | `cargo` | Cargo.toml 路径，`kind = "cargo"` **必填** |
| `features` | `cargo` | cargo 特性列表 |
| `cargo_args` | `cargo` | 传给 cargo 的额外参数 |
| `program` | `custom` | 要执行的程序，**必填** |
| `args` | `custom` | 传给 `program` 的参数 |
| `inputs` | `custom` | 步骤输入文件（用于指纹与增量判断） |
| `outputs` | `custom` | 步骤产物，**至少一个产物或 `stdout`**；首个产物为主产物 |

### 校验规则（逐字）

- `target \`{name}\` cannot link to itself` — 不能将自身加入 `links`。
- `target \`{name}\`: kind "custom" requires \`program\``
- `target \`{name}\`: kind "custom" requires at least one output or \`stdout\``
- `target \`{name}\`: \`sources\` must not be empty` — `object` 以及所有非 custom 目标都需要 `sources`。
- `target \`{name}\`: kind "cargo" requires \`manifest\``
- `target \`{name}\`: kind "rust" requires exactly one source file (the crate root)`
- `target \`{name}\`: invalid \`pkg_config\` package \`{package}\` (expected a name such as "gtk+-3.0")` — 包名不能为空、不能以 `-` 开头、不能含空白。
- `target \`{name}\`: \`pkg_config\` is only supported for C, C++ and object targets` — `rust`/`cargo`/`custom` 目标不能使用。

### 可运行目标

`wbuild run` / `wbuild test` 需要可运行目标。可运行的 kind：`exe`、`cargo`、`custom`，以及 `rust`（`crate_type` 为空或 `"bin"`）。若未指定目标名，WBuild 会选第一个可产生 artifact 的目标；否则报：

> `no executable targets configured; declare one with \`kind = \"exe\"\` or pass a target name`

### 完整示例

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

[target.app]
kind = "exe"
sources = ["src/**/*.c"]
include = ["include"]
links = ["core"]
cflags = ["-Wall", "-Wextra"]

[target.gen]
kind = "custom"
program = "tool"
args = ["--in", "a.txt", "--out", "gen/b.c"]
inputs = ["a.txt"]
outputs = ["gen/b.c", "gen/b.h"]

[target.app_tests]
kind = "exe"
sources = ["tests/*.c"]
links = ["core"]
test = true

[profiles.release]
opt = 3
defines = ["FAST=1"]

[toolchain.musl]
compiler = "musl-gcc"
target = "x86_64-linux-musl"

[target.cross]
sources = ["src/main.c"]
toolchain = "musl"
```

---

## [vars]

项目级变量表，供任务（`[task.<name>]`）的命令插值使用。键必须是合法标识符（字母、数字、`_`，且不以数字开头）。

| 字段 | 类型 | 默认 | 说明 |
| --- | --- | --- | --- |
| `<NAME>` | `string` | — | 变量名到大写字符串的映射 |

```toml
[vars]
PREFIX = "dist"
CC = "clang"
```

## [env]

项目级环境变量表。两项作用：

1. 参与任务命令的变量插值（优先级低于 `[vars]`）；
2. 执行任务时导出到子进程环境。

| 字段 | 类型 | 默认 | 说明 |
| --- | --- | --- | --- |
| `<NAME>` | `string` | — | 环境变量名到值的映射，名字不能为空 |

## [task.<name>]

任务是一组**按顺序执行**的 shell 命令行。构建目标只描述如何编译，任务是其余的逃生口（格式化、打包、部署、清理）。任务**不参与增量与缓存**：每次被调用都会执行。

| 字段 | 类型 | 默认 | 说明 |
| --- | --- | --- | --- |
| `desc` | `string` | 无 | 描述，`wbuild list` 与 `wbuild task --list` 中显示 |
| `cmd` | `string` 或 `string[]` | (必填) | shell 命令行；单个字符串等价于单元素数组。别名：`commands`、`run` |
| `deps` | `string[]` | `[]` | 必须先完成的其他任务名（拓扑排序，成环报错） |
| `platforms` | `string[]` | `[]` | 平台过滤，见下节；留空表示所有平台 |
| `vars` | `table` | `{}` | 任务级变量，优先级最高 |
| `env` | `table` | `{}` | 任务级环境变量，导出到命令并参与插值 |

### 执行语义

- 命令通过平台 shell 执行：Windows 用 `cmd /C`，其他平台用 `sh -c`。工作目录是项目根目录。这与构建步骤的"绝不经过 shell、绝不拼接字符串"约束相反，是刻意保留的逃生口。
- 命令逐条串行执行；首个返回非零退出码的命令会终止该任务，后续任务不再运行，`wbuild` 以该退出码结束。
- 不带任务名调用 `wbuild task` 时，运行当前平台上所有任务；作为依赖被引入的任务即使自身平台不匹配，也会随上游任务一起跳过。
- `deps` 只能指向任务，不能指向构建目标。

### platforms 过滤

每个条目是 `os` 或 `os/arch`，大小写不敏感，任意一条匹配即视为命中。

| 写法 | 含义 |
| --- | --- |
| `default`、`any`、`all`、`*` | 恒真 |
| `windows`、`linux`、`macos` | 单一系统（别名 `win32`、`darwin`、`osx` 等会归一化） |
| `unix` | 所有类 Unix 系统（`linux`、`macos`、BSD 等），不含 Windows |
| `linux/amd64` | 系统 + 架构同时匹配 |
| `linux/any` | 等价于 `linux` |
| `arm64` | 未知架构会报错 |

架构归一化：`x86_64`/`x64`/`64` → `amd64`，`x86`/`i686`/`32` → `386`，`aarch64` → `arm64`，`armv7` → `arm`。

### 变量插值

命令行与 `desc` 之外的所有字符串（`cmd`、`env` 值）都会做插值：

| 形式 | 含义 |
| --- | --- |
| `$NAME` | 变量值；未定义时报错 |
| `${NAME}` | 同上，可容纳非标识符边界 |
| `$$` | 字面量 `$` |
| 其他 `$` | 原样保留（便于书写 `awk '{print $1}'`） |

变量查找顺序（后者覆盖前者）：系统环境变量 → `$OS`/`$ARCH`/`$ARGS` → 项目 `[env]` → 项目 `[vars]` → 任务 `env` → 任务 `vars`。

内置变量：

| 变量 | 含义 |
| --- | --- |
| `$OS` | 归一化后的宿主系统，如 `windows`、`linux`、`macos` |
| `$ARCH` | 归一化后的宿主架构，如 `amd64`、`arm64` |
| `$ARGS` | `wbuild task NAME -- ...` 中 `--` 之后的参数，以空格连接，含空格的参数会被双引号包裹 |

### 校验规则（逐字）

- `task \`{name}\`: \`cmd\` must not be empty`
- `task \`{name}\`: invalid platform filter: unknown operating system \`{os}\` in platform filter \`{raw}\``
- `task \`{name}\`: invalid platform filter: unknown architecture \`{arch}\` in platform filter \`{raw}\``
- `task \`{name}\`: \`{key}\` is not a valid variable name (letters, digits, \`_\`)`
- `task \`{name}\`: \`desc\` must not be empty when present`
- `task \`{name}\` cannot depend on itself`
- `task \`{name}\`: unknown dependency \`{dep}\``
- `task \`{name}\`: \`{dep}\` is a build target, not a task; depend on tasks only`
- `\`{name}\` is declared both as a target and as a task`
- `nothing to do: add at least one \`[target.<name>]\` or \`[task.<name>]\` table` — 目标与任务都为空。

### 完整示例

```toml
[vars]
PREFIX = "dist"

[task.fmt]
desc = "格式化源码"
cmd = "cargo fmt --all"

[task.docs]
desc = "生成文档"
platforms = ["unix"]
cmd = ["mkdir -p $PREFIX/doc", "cp README.md $PREFIX/doc/"]

[task.package]
desc = "打包发布产物"
deps = ["docs"]
platforms = ["windows", "linux/amd64", "macos/arm64"]
cmd = [
  "wbuild build -p release",
  "echo packaging for $OS/$ARCH into $PREFIX",
]
```

```console
$ wbuild task package
WBuild 0.1.1  |  tasks  |  2 task(s)  |  linux/amd64

[1/2] docs 生成文档
      $ mkdir -p dist/doc
      $ cp README.md dist/doc/

[2/2] package 打包发布产物
      $ wbuild build -p release
      $ echo packaging for linux/amd64 into dist
packaging for linux/amd64 into dist

Finished 2 task(s) in 1.02s
```

---

> 提示：`wbuild configure` 可在不构建的前提下打印已解析的配置与目标摘要，便于检查 `wbuild.toml` 是否按预期生效。
