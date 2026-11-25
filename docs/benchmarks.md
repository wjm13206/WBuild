# 基准测试

本页记录 WBuild 的构建性能测试方法、复现步骤与实测数据。

## 测试方法

所有基准在同一机器上按以下场景测量：

1. **冷构建**：从无任何产物与缓存的状态下首次完整构建。
2. **无改动重建**：不修改任何源码，再次构建，预期全部命中缓存或 up-to-date。
3. **单文件增量**：修改单个源文件，仅重建受影响的步骤及其下游依赖。

每个场景运行 3 次并取中位数。WBuild 的冷构建使用 `--no-cache`，与其他构建系统一样完整执行所有步骤；另外单独测量 `wbuild clean`（保留缓存）后的缓存恢复耗时。

## 复现步骤

基准脚本会生成一个包含 120 个 C 源文件与 `main.c` 的单目标项目，并分别为 WBuild、Make、Ninja 与 CMake + Ninja 生成等价配置：

```console
# 1. 构建 release 版 wbuild
cargo build --release

# 2. 运行基准（Linux）
bench/run-bench.sh --sources 120 --runs 3

# Windows
powershell -ExecutionPolicy Bypass -File bench/run-bench.ps1 -Sources 120 -Runs 3
```

脚本依次测量冷构建、无改动重建与单文件增量，并额外测量 WBuild 的缓存恢复路径。结果写入 `bench/RESULTS.md` 与 `bench/results.csv`，中间文件位于 `bench/work`（已被 git 忽略）。

若只观察单个项目，也可以手动执行：

```console
wbuild clean --all
wbuild build --timings     # 冷构建
wbuild build --timings     # 无改动重建
# 修改一个源文件后
wbuild build --timings     # 单文件增量
wbuild profile             # 查看最慢步骤
```

## 实测数据

测试环境：Intel Core i5-8350U（8 逻辑核）、Linux x86_64、gcc 16.2.1、Ninja 1.13.2、CMake 4.5.1、WBuild 0.1.2。

| 工具 | 冷构建 | 无改动重建 | 单文件增量 |
| --- | ---: | ---: | ---: |
| Make | 900 ms | 37 ms | 106 ms |
| Ninja | 843 ms | 6 ms | 87 ms |
| CMake + Ninja | 856 ms | 30 ms | 110 ms |
| **WBuild** | **830 ms** | **8 ms** | **32 ms** |

WBuild 在保留缓存的情况下执行 `clean` 再构建：**19 ms**。

数据来源：`bench/RESULTS.md` 与 `bench/results.csv`（仓库 `bench/` 目录）。测试项目为由基准脚本生成的单目标 C 项目，所有构建系统使用相同的 `gcc -O0 -g` 参数。

## 结果解读

- **冷构建**：WBuild 为 830 ms，与 Ninja（843 ms）、CMake + Ninja（856 ms）、Make（900 ms）处于同一量级，并发调度与工具链探测开销可控。
- **无改动重建**：WBuild 为 8 ms，接近 Ninja（6 ms）的无状态快速路径，优于 Make（37 ms）与 CMake + Ninja（30 ms）。
- **单文件增量**：WBuild 为 32 ms，明显快于其他工具，受益于 BLAKE3 内容指纹与自动依赖追踪，仅重建受影响步骤及其下游。
- **缓存恢复**：清理产物但保留缓存后，WBuild 仅需 19 ms 即可恢复全部输出。

> 基准数据会随硬件、工具链版本与项目规模变化，仅供参考；建议在目标环境下用上述脚本自行复现。
