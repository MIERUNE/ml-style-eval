# Coverage from MapLibre integration styles

Measured 2026-12-18 on macOS arm64, Rust 1.100.1, LLVM 23 and Node 26.13.0.
The working tree was based on a8d4472 with local matcher changes.
Both targets used the same binaries for the two seed sets. The baseline
contains 559 distinct expressions and the number-format precision case.
The expanded set adds 451 distinct inputs from 1,865 Style Spec render
styles and 1,870 GL JS render and query styles, including 107 stop objects.

| Target | Baseline cov | Expanded cov | After mutations with expanded seeds |
| --- | ---: | ---: | ---: |
| expression | 4,246 | 4,573 | 5,046 at 100,000 runs |
| style | 7,006 | 7,574 | 7,867 at 20,000 runs |

The first two columns use seed replay only. The last column comes from
a separate run with a fresh writable corpus. Neither run reported a failure.
libFuzzer counts instrumented coverage points. Counts can vary across runs
and builds and do not measure agreement with JavaScript.

## Reproduction

Set LIBFUZZER as described in [development](../development.md).
Use a fresh build directory so previous mutations cannot affect the run.

```sh
export CARGO_TARGET_DIR="$(mktemp -d)"
node scripts/fuzz.ts -seed=42 -runs=100000
FUZZ_TARGET=style node scripts/fuzz.ts -seed=42 -runs=20000
root="$CARGO_TARGET_DIR/fuzz"
# The runner writes the original expressions first and the precision case separately.
mkdir "$root/baseline"
for i in $(seq 0 558) precision; do
    cp "$root/seeds/unique-1010/$i" "$root/baseline/"
done
for corpus in "$root/baseline" "$root/seeds/unique-1010"; do
    "$root/expression" -seed=42 -runs=0 -max_len=4096 "$corpus"
    "$root/style/style" -seed=42 -runs=0 -max_len=4096 "$corpus"
done
```

The indices and directory names above apply to the measured fixture versions.

## CI iteration counts

Measured on the same local platform with the expanded seed set. Each row
uses three fresh writable corpora. Times include seed replay and exclude
compilation and seed generation. Each column reports its own median.

| Target | Runs | Seconds | cov |
| --- | ---: | ---: | ---: |
| expression | 10,000 | 0.78 | 4,686 |
| expression | 50,000 | 0.95 | 4,959 |
| style | 2,000 | 3.50 | 7,599 |
| style | 5,000 | 5.87 | 7,690 |
| style | 10,000 | 4.89 | 7,761 |

For each seed, summing both target times gives a median of 4.36 seconds
at 10,000 and 2,000 runs and 6.10 seconds at 50,000 and 10,000 runs.
CI uses the latter counts. Timings varied with local load, especially
for style. The sample cannot establish a speed advantage for 10,000
over 5,000 runs or predict Ubuntu runner times.

Build both binaries as above and run the following in the same Bash session.
Read the wall time and the final DONE cov for each invocation.

```bash
for seed in 42 43 44; do
    for target in expression style; do
        d="$root"
        counts="10000 50000"
        if [ "$target" = style ]; then
            d="$root/style"
            counts="2000 5000 10000"
        fi
        for n in $counts; do
            out="$(mktemp -d "$root/run.XXXXXX")"
            time "$d/$target" -seed="$seed" -runs="$n" -timeout=5 -max_len=4096 \
                -rss_limit_mb=512 -dict="$d/expression.dict" -artifact_prefix="$out/" \
                "$out" "$d/seeds/unique-1010"
        done
    done
done
```
