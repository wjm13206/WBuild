# WBuild Benchmark Results

Generated: 2026-11-25 15:31:59

| Item | Value |
| --- | --- |
| CPU | Intel(R) Core(TM) i5-8350U CPU @ 1.70GHz (8 logical cores) |
| OS | Linux 7.3.5-arch1-1-surface x86_64 |
| Jobs | 8 |
| Sources | 120 C files + main.c |
| Runs | 3 (median) |
| Compiler | gcc (GCC) 16.2.1 20260810 |
| Ninja | 1.13.2 |
| CMake | 4.5.1 |
| WBuild | WBuild 0.1.2 |

| Tool | Cold build | No-op rebuild | 1-file incremental |
| --- | ---: | ---: | ---: |
| Make | 899.9 ms | 37.2 ms | 106.1 ms |
| Ninja | 843.2 ms | 5.9 ms | 87.3 ms |
| CMake+Ninja | 856.0 ms | 30.1 ms | 109.5 ms |
| WBuild | 829.7 ms | 7.7 ms | 31.6 ms |

WBuild `clean` (outputs removed, cache kept) then build: **19.1 ms**.

Notes:

- All builds compile the same generated project with `gcc -O0 -g` and `-j 8`.
- WBuild cold builds run with `--no-cache` for a fair comparison; the cache-reuse line measures the restore path.
- CMake configure (`cmake -G Ninja`) took 212.6 ms once and is excluded from build timings.
- Timings include process startup. Only wall-clock build time is measured; no synthetic sleeps.
