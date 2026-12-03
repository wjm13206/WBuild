# WBuild

> **Fast. Simple. Incremental.**

WBuild 是一个用 Rust 编写的现代通用构建系统。

```toml
[project]
name = "hello"

[target.app]
kind = "exe"
sources = ["src/**/*.c"]
```

```console
$ wbuild build
WBuild 0.1.0  |  profile debug  | 5 steps | 12 jobs

[1/5] CC src/main.c                    187ms  built
...
Finished 5 built in 514ms
  -> app build/debug/app.exe
```

## 特性

- **快速**
- **简单**
- **精准增量**
- **本地缓存**
- **缓存容量管理**：`wbuild cache gc --max-size 5G` 按 LRU 淘汰；`[build] cache_dir` / `WBUILD_CACHE_DIR` 可让多个 checkout 共享缓存
- **自动依赖追踪**
- **pkg-config 集成**：目标级 `pkg_config`，编译自动加 `--cflags`、链接自动加 `--libs`
- **`-k` / `--keep-going`**：某步失败后继续构建无关目标，只有失败目标的下游停下来
- **多目标**
- **工具链管理**
- **灵活的自定义步骤**
- **声明式任务**：`[task.<name>]` 里的 shell 任务，带依赖排序、平台过滤与变量插值
- **跨平台**

## 安装

```console
cargo install --path .
# 或者
cargo build --release
```

需要 Rust 1.89 或更新版本

## 快速开始

```console
wbuild init myapp
cd myapp
wbuild build
./build/debug/app          # Windows: build\debug\app.exe
wbuild build -p release     # 优化构建
```

`wbuild init` 会生成一个可立即构建的 C 项目骨架（`wbuild.toml` + `src/main.c`）。

## 命令

| 命令 | 说明 |
| --- | --- |
| `wbuild build [TARGET...]` | 构建全部或指定目标 |
| `wbuild rebuild [TARGET...]` | 先清理再构建 |
| `wbuild run [TARGET] -- [ARGS...]` | 构建后运行可执行产物；`custom` 目标则先构建其 `links`，再运行 `program + args`，`--` 之后的参数原样传入 |
| `wbuild test [TARGET...]` | 构建并运行所有 `test = true` 的目标 |
| `wbuild task [NAME...] [--list] [--dry-run] [-- ARGS...]` | 运行 `[task.<name>]` 声明的 shell 任务，按 `deps` 排序；`--list` 只列出不执行 |
| `wbuild clean [--all]` | 删除输出目录；`--all` 同时删除状态、哈希索引与缓存 |
| `wbuild list` | 列出目标、依赖与任务 |
| `wbuild configure` | 打印解析后的 profile、路径与目标，不执行构建 |
| `wbuild profile` | 读取 `.wbuild/timings.json`，列出最慢的步骤 |
| `wbuild cache [stats\|clean\|dir]` | 查看缓存统计、清空缓存或打印缓存目录 |
| `wbuild doctor` | 显示配置路径与检测到的工具链 |
| `wbuild graph [-o out.dot]` | 输出 Graphviz DOT 构建图 |
| `wbuild compdb [-o FILE] [TARGET...]` | 生成 clangd 使用的 `compile_commands.json`；`-o -` 输出到标准输出 |
| `wbuild watch` | 轮询源文件并自动重建（500ms） |
| `wbuild version` | 打印版本与宿主平台 |
| `wbuild init [DIR] [--name N] [--force]` | 生成项目骨架 |

构建选项：`--force`、`--dry-run`、`--timings`、`--explain`、`--print-commands`、`--no-cache`。

全局选项：`-C/--directory DIR`、`-f/--file FILE`、`-j/--jobs N`、`-p/--profile NAME`、`-v/--verbose`、`-q/--quiet`、`--no-color`。

详细命令行说明请参阅：[命令行参考](docs/cli.md)。

### 测试目标

```toml
[target.app_tests]
kind = "exe"
sources = ["tests/*.c"]
links = ["core"]
test = true
```

```console
$ wbuild test
...
test app_tests (build/debug/app_tests)
  ok
all 1 test target(s) passed
```

没有标记任何 `test = true` 时，`wbuild test` 会给出明确错误。

## 任务

构建目标只描述"如何编译"，其余工作（格式化、打包、部署）用 `[task.<name>]` 声明。任务是 shell 命令行序列，按 `deps` 排序执行，并支持平台过滤与变量插值：

```toml
[vars]
PREFIX = "dist"

[task.fmt]
desc = "格式化源码"
cmd = "cargo fmt --all"

[task.package]
desc = "打包发布产物"
deps = ["fmt"]
platforms = ["unix"]                # 这些命令需要 POSIX shell，Windows 上自动跳过
cmd = [
  "wbuild build -p release",
  "mkdir -p $PREFIX",
  "cp build/release/app $PREFIX/",
]
```

```console
$ wbuild task package
WBuild 0.1.1  |  tasks  |  2 task(s)  |  linux/amd64

[1/2] fmt 格式化源码
      $ cargo fmt --all

[2/2] package 打包发布产物
      $ wbuild build -p release
      ...
Finished 2 task(s) in 1.24s
```

- `platforms`：`windows`、`linux`、`macos`、`unix`，可加架构如 `linux/amd64`；留空表示所有平台。
- 变量：`$NAME` 或 `${NAME}`，查找顺序为任务 `vars` > 任务 `env` > 项目 `[vars]` > 项目 `[env]` > `$OS`/`$ARCH`/`$ARGS` > 系统环境变量；`$$` 表示字面量 `$`。
- `wbuild task` 不带参数时运行当前平台上所有任务；`--list` 只列出，`--dry-run` 只打印命令，`--` 之后的参数会作为 `$ARGS` 传给命令。

## 架构

WBuild 由 `cli`、`config`、`toolchain`、`plan`、`graph`、`exec`、`state`、`cache`、`hash`、`depfile`、`engine`、`task`、`watch`、`util` 等模块组成，详见：[架构](docs/architecture.md)。

## 基准测试

| 工具 | 冷构建 | 无改动重建 | 单文件增量 |
| --- | ---: | ---: | ---: |
| Make | 900 ms | 37 ms | 106 ms |
| Ninja | 843 ms | 6 ms | 87 ms |
| CMake + Ninja | 856 ms | 30 ms | 110 ms |
| **WBuild** | **830 ms** | **8 ms** | **32 ms** |

详见：[基准测试](docs/benchmarks.md)。

## 完整文档

全部中文文档位于 `docs/` 目录：

- [快速开始](docs/getting-started.md)
- [配置参考](docs/configuration.md)
- [示例集](docs/cookbook.md)
- [命令行参考](docs/cli.md)
- [增量与缓存](docs/incrementality.md)
- [架构](docs/architecture.md)
- [基准测试](docs/benchmarks.md)
- [开发](docs/development.md)

索引页：[docs/README.md](docs/README.md)

**WBuild — Fast. Simple. Incremental.**
