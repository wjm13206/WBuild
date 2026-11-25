#!/usr/bin/env bash
#
# WBuild benchmark harness (Linux).
#
# Generates an identical C project for each build system, then measures:
#   cold build, no-op rebuild, single-file incremental rebuild (median of --runs).
#
# Usage:
#   bench/run-bench.sh
#   bench/run-bench.sh --sources 200 --runs 5 --jobs 8
#
# Results are written to bench/RESULTS.md and bench/results.csv.
# Build context lives in bench/work (git-ignored).

set -euo pipefail

sources=120
jobs=$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 1)
runs=3

while [[ $# -gt 0 ]]; do
    case "$1" in
        --sources)
            sources=$2
            shift 2
            ;;
        --jobs)
            jobs=$2
            shift 2
            ;;
        --runs)
            runs=$2
            shift 2
            ;;
        -h|--help)
            sed -n '2,14p' "$0" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        *)
            echo "unknown option: $1" >&2
            exit 2
            ;;
    esac
done

bench=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
root=$(dirname "$bench")
work="$bench/work"
wbuild=${WBUILD:-$root/target/release/wbuild}

if [[ ! -x "$wbuild" ]]; then
    echo "missing $wbuild - run: cargo build --release" >&2
    exit 1
fi

for tool in gcc make cmake; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "missing required tool: $tool" >&2
        exit 1
    fi
done

ninja=$(command -v "${NINJA:-ninja}" 2>/dev/null || true)
if [[ -n "$ninja" && ! -x "$ninja" ]]; then
    ninja=""
fi

rm -rf "$work"
mkdir -p "$work/results"

master_src="$work/src"
master_inc="$work/include"
mkdir -p "$master_src" "$master_inc"

cat > "$master_inc/shared.h" <<'EOF'
#ifndef SHARED_H
#define SHARED_H

static inline int scale(int x, int k) {
    return x * k + (k & 7);
}

#endif
EOF

main="$master_src/main.c"
{
    echo '#include <stdio.h>'
    echo '#include "shared.h"'
    for ((i = 0; i < sources; i++)); do
        printf 'extern int gen_%03d(int);\n' "$i"
    done
    echo 'int main(void) {'
    echo '    long sum = 0;'
    for ((i = 0; i < sources; i++)); do
        printf '    sum += gen_%03d(%d);\n' "$i" "$i"
    done
    echo '    printf("%ld\\n", sum);'
    echo '    return 0;'
    echo '}'
} > "$main"

for ((i = 0; i < sources; i++)); do
    cat > "$(printf '%s/gen_%03d.c' "$master_src" "$i")" <<EOF
#include "shared.h"

int gen_$(printf '%03d' "$i")(int x) {
    int y = scale(x, $((i + 1)));
    return y + $i;
}
EOF
done

init_project() {
    local name=$1
    local dir="$work/$name"
    mkdir -p "$dir"
    cp -R "$master_src" "$dir/src"
    cp -R "$master_inc" "$dir/include"
    printf '%s\n' "$dir"
}

# ---------------------------------------------------------------- WBuild

wdir=$(init_project wbuild)
cat > "$wdir/wbuild.toml" <<'EOF'
[project]
name = "bench"
out_dir = "build"

[target.app]
kind = "exe"
sources = ["src/*.c"]
include = ["include"]
EOF

# ---------------------------------------------------------------- Make

mdir=$(init_project make)
cat > "$mdir/Makefile" <<'EOF'
CC := gcc
CFLAGS := -O0 -g -Iinclude -MMD -MP
SRCS := $(wildcard src/*.c)
OBJS := $(patsubst src/%.c,obj/%.o,$(SRCS))

app: $(OBJS)
	$(CC) -o $@ $(OBJS)

obj/%.o: src/%.c
	$(CC) $(CFLAGS) -c $< -o $@

-include $(OBJS:.o=.d)

.PHONY: clean
clean:
	rm -f app obj/*.o obj/*.d
EOF
mkdir -p "$mdir/obj"

# ---------------------------------------------------------------- Ninja

ndir=""
if [[ -n "$ninja" ]]; then
    ndir=$(init_project ninja)
    {
        echo 'rule cc'
        echo '  command = gcc -O0 -g -Iinclude -MMD -MF $out.d -c $in -o $out'
        echo '  depfile = $out.d'
        echo '  deps = gcc'
        echo ''
        echo 'rule link'
        echo '  command = gcc -o $out $in'
        echo ''
        for ((i = 0; i < sources; i++)); do
            printf 'build obj/gen_%03d.o: cc src/gen_%03d.c\n' "$i" "$i"
        done
        printf 'build obj/main.o: cc src/main.c\n'
        printf '\nbuild app: link'
        for ((i = 0; i < sources; i++)); do
            printf ' obj/gen_%03d.o' "$i"
        done
        printf ' obj/main.o\n'
        echo 'default app'
    } > "$ndir/build.ninja"
    mkdir -p "$ndir/obj"
fi

# ---------------------------------------------------------------- CMake + Ninja

cdir=""
if [[ -n "$ninja" ]]; then
    cdir=$(init_project cmake)
    cat > "$cdir/CMakeLists.txt" <<'EOF'
cmake_minimum_required(VERSION 3.20)
project(bench C)
set(CMAKE_C_STANDARD 11)
file(GLOB SOURCES CONFIGURE_DEPENDS src/*.c)
add_executable(app ${SOURCES})
target_include_directories(app PRIVATE include)
target_compile_options(app PRIVATE -O0 -g)
EOF
fi

# ---------------------------------------------------------------- systems

systems=()
[[ -n "$mdir" ]] && systems+=(Make)
[[ -n "$ndir" ]] && systems+=(Ninja)
[[ -n "$cdir" ]] && systems+=(CMake+Ninja)
systems+=(WBuild)

clean_system() {
    case "$1" in
        Make)
            run_capture "$work/results/clean.log" make -C "$mdir" clean
            ;;
        Ninja)
            run_capture "$work/results/clean.log" "$ninja" -C "$ndir" -t clean
            ;;
        CMake+Ninja)
            run_capture "$work/results/clean.log" cmake --build "$cdir/build" --target clean
            ;;
        WBuild)
            run_capture "$work/results/clean.log" "$wbuild" -C "$wdir" clean --all
            rm -rf "$wdir/build"
            ;;
    esac
}

build_system() {
    case "$1" in
        Make)
            run_capture "$work/results/$1.log" make -C "$mdir" -j "$jobs"
            ;;
        Ninja)
            run_capture "$work/results/$1.log" "$ninja" -C "$ndir" -j "$jobs"
            ;;
        CMake+Ninja)
            run_capture "$work/results/$1.log" cmake --build "$cdir/build" --parallel "$jobs"
            ;;
        WBuild)
            run_capture "$work/results/$1.log" "$wbuild" -C "$wdir" build -j "$jobs" --no-cache
            ;;
    esac
}

run_capture() {
    local log=$1
    shift
    if ! "$@" >"$log" 2>&1; then
        echo "command failed: $*" >&2
        tail -40 "$log" >&2
        exit 1
    fi
}

measure_system() {
    local name=$1
    local mode=${2:-}
    local start end
    start=$(date +%s%N)
    if [[ "$mode" == "cache" ]]; then
        run_capture "$work/results/$name.cache.log" "$wbuild" -C "$wdir" build -j "$jobs"
    else
        build_system "$name"
    fi
    end=$(date +%s%N)
    awk -v s="$start" -v e="$end" 'BEGIN { printf "%.1f", (e - s) / 1000000 }'
}

median() {
    sort -n | awk '
        { values[NR] = $1 }
        END {
            if (NR == 0) { print "n/a"; exit }
            if (NR % 2 == 1) printf "%.1f", values[(NR + 1) / 2]
            else printf "%.1f", (values[NR / 2] + values[NR / 2 + 1]) / 2
        }'
}

# ---------------------------------------------------------------- setup

echo "WBuild benchmark: $sources sources, jobs=$jobs, runs=$runs, cpu=$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 1)"

cmake_configure=""
if [[ -n "$cdir" ]]; then
    start=$(date +%s%N)
    run_capture "$work/results/cmake-configure.log" \
        cmake -S "$cdir" -B "$cdir/build" -G Ninja \
        -DCMAKE_MAKE_PROGRAM="$ninja" -DCMAKE_BUILD_TYPE=Debug
    end=$(date +%s%N)
    cmake_configure=$(awk -v s="$start" -v e="$end" 'BEGIN { printf "%.1f", (e - s) / 1000000 }')
    echo "  cmake configure: ${cmake_configure} ms"
fi

# Warm up the file system cache, then measure.
for name in "${systems[@]}"; do
    clean_system "$name"
    build_system "$name"
done

for name in "${systems[@]}"; do
    : > "$work/results/$name.cold"
    : > "$work/results/$name.noop"
    : > "$work/results/$name.incr"
done

for ((run = 1; run <= runs; run++)); do
    for name in "${systems[@]}"; do
        clean_system "$name"
        cold=$(measure_system "$name")
        noop=$(measure_system "$name")

        # Mutate exactly one translation unit, then rebuild.
        case "$name" in
            Make) victim="$mdir/src/gen_000.c" ;;
            Ninja) victim="$ndir/src/gen_000.c" ;;
            CMake+Ninja) victim="$cdir/src/gen_000.c" ;;
            WBuild) victim="$wdir/src/gen_000.c" ;;
        esac
        printf '/* incremental run %d */\n' "$run" >> "$victim"
        incr=$(measure_system "$name")

        printf '%s\n' "$cold" >> "$work/results/$name.cold"
        printf '%s\n' "$noop" >> "$work/results/$name.noop"
        printf '%s\n' "$incr" >> "$work/results/$name.incr"
        printf '  run %d/%d %s: cold=%sms noop=%sms incr=%sms\n' \
            "$run" "$runs" "$name" "$cold" "$noop" "$incr"
    done
done

# ---------------------------------------------------------------- WBuild cache reuse (extra)

# Populate the cache first, then measure restoring into a cleaned tree.
run_capture "$work/results/cache-populate.log" "$wbuild" -C "$wdir" clean --all
run_capture "$work/results/cache-populate.log" "$wbuild" -C "$wdir" build -j "$jobs"

: > "$work/results/cache-clean"
for ((run = 1; run <= runs; run++)); do
    run_capture "$work/results/cache-clean.log" "$wbuild" -C "$wdir" clean
    cache_ms=$(measure_system WBuild cache)
    printf '%s\n' "$cache_ms" >> "$work/results/cache-clean"
done
cache_median=$(median < "$work/results/cache-clean")

# ---------------------------------------------------------------- report

gcc_version=$(gcc --version | head -1)
cmake_version=$(cmake --version | head -1 | sed 's/^cmake version //')
wbuild_version=$("$wbuild" version | head -1)
ninja_version=""
if [[ -n "$ninja" ]]; then
    ninja_version=$("$ninja" --version)
fi
cpu_name=$(awk -F: '/model name/ { sub(/^[ \t]+/, "", $2); print $2; exit }' /proc/cpuinfo 2>/dev/null || uname -m)
logical_cpus=$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 1)

printf '\n%-12s %12s %12s %12s\n' Tool 'Cold build' 'No-op' '1-file'
for name in "${systems[@]}"; do
    cold=$(median < "$work/results/$name.cold")
    noop=$(median < "$work/results/$name.noop")
    incr=$(median < "$work/results/$name.incr")
    printf '%-12s %10s ms %10s ms %10s ms\n' "$name" "$cold" "$noop" "$incr"
done

stamp=$(date '+%Y-%m-%d %H:%M:%S')
{
    echo '# WBuild Benchmark Results'
    echo ''
    echo "Generated: $stamp"
    echo ''
    echo '| Item | Value |'
    echo '| --- | --- |'
    echo "| CPU | $cpu_name ($logical_cpus logical cores) |"
    echo "| OS | $(uname -srm) |"
    echo "| Jobs | $jobs |"
    echo "| Sources | $sources C files + main.c |"
    echo "| Runs | $runs (median) |"
    echo "| Compiler | $gcc_version |"
    if [[ -n "$ninja_version" ]]; then
        echo "| Ninja | $ninja_version |"
    fi
    echo "| CMake | $cmake_version |"
    echo "| WBuild | $wbuild_version |"
    echo ''
    echo '| Tool | Cold build | No-op rebuild | 1-file incremental |'
    echo '| --- | ---: | ---: | ---: |'
    for name in "${systems[@]}"; do
        cold=$(median < "$work/results/$name.cold")
        noop=$(median < "$work/results/$name.noop")
        incr=$(median < "$work/results/$name.incr")
        echo "| $name | $cold ms | $noop ms | $incr ms |"
    done
    echo ''
    echo "WBuild \`clean\` (outputs removed, cache kept) then build: **$cache_median ms**."
    echo ''
    echo 'Notes:'
    echo ''
    echo "- All builds compile the same generated project with \`gcc -O0 -g\` and \`-j $jobs\`."
    echo '- WBuild cold builds run with `--no-cache` for a fair comparison; the cache-reuse line measures the restore path.'
    if [[ -n "$cmake_configure" ]]; then
        echo "- CMake configure (\`cmake -G Ninja\`) took $cmake_configure ms once and is excluded from build timings."
    fi
    echo '- Timings include process startup. Only wall-clock build time is measured; no synthetic sleeps.'
} > "$bench/RESULTS.md"

{
    echo 'tool,cold_ms,noop_ms,incremental_ms'
    for name in "${systems[@]}"; do
        cold=$(median < "$work/results/$name.cold")
        noop=$(median < "$work/results/$name.noop")
        incr=$(median < "$work/results/$name.incr")
        echo "$name,$cold,$noop,$incr"
    done
} > "$bench/results.csv"

echo ''
echo "wrote bench/RESULTS.md and bench/results.csv (cache-reuse: $cache_median ms)"
