#!/usr/bin/env python3
"""Run exact, optimised platform tests in fresh processes for each HT backend."""

import argparse
import os
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
BACKENDS = {"x86_64": ("avx2", "avx2-bmi2"), "aarch64": ("neon",)}
# The live AVX2 reader unpacks directly. BMI2 and NEON read prepared words.
HT_HITS = {
    "scalar": set(),
    "avx2": {"avx2-reconstruct"},
    "avx2-bmi2": {"avx2-reconstruct", "avx2-prepared", "bmi2-codeword", "bmi2-extract"},
    "neon": {"neon-codeword", "neon-prepared", "neon-reconstruct"},
}
STREAMS = {"rgb53": 3, "ht53": 1, "grey97": 1, "rate97": 1}


def require_test(lines: list[str], name: str) -> None:
    if lines.count(f"test {name} ... ok") != 1 or sum(
        line.startswith("test result: ok. 1 passed; 0 failed; 0 ignored;") for line in lines
    ) != 1:
        raise ValueError(f"expected exactly one passed test named {name}")


def require_streams(lines: list[str], backend: str) -> None:
    # Only full, successful parallel encodes count. In particular the
    # deliberate short-output failure can start its own workers.
    for name, components in STREAMS.items():
        serial = lines.index(f"serial {name}")
        limits = lines.index(f"limits {name}")
        parallel = lines.index(f"parallel {name}")
        decode = lines.index(f"decode {name}")
        if not serial < limits < parallel < decode:
            raise ValueError(f"{name} stages out of order")
        if any(line.startswith("wavelet participants ") for line in lines[serial:limits]):
            raise ValueError(f"{name} exceeded the serial thread budget")
        joins = [line for line in lines[parallel:decode] if line.startswith("wavelet participants ")]
        if joins != ["wavelet participants 2"] * (2 * components):
            raise ValueError(f"{name} expected two threads on both axes per component, got {joins}")

    start = lines.index("decode ht53")
    end = lines.index("complete ht53")
    hits = {line.removeprefix("kernel ") for line in lines[start:end] if line.startswith("kernel ")}
    if hits != HT_HITS[backend]:
        raise ValueError(f"{backend} HT kernel evidence differs: {sorted(hits)}")


def run_test(target: str, backend: str, binary: str, name: str, *, ignored=False) -> list[str]:
    command = ["cargo", "test", "--release", "--locked", "--target", target]
    if binary == "accel":
        command += ["-p", "emuella-j2k-accel", "--features", "simd", "--lib"]
    else:
        command += ["-p", "emuella-j2k-test-support", "--features", "parallel,simd", "--test", binary]
    command += ["--", name, "--exact", "--color", "never"]
    if ignored:
        command += ["--ignored", "--show-output"]
    env = dict(os.environ, EMUELLA_J2K_HT_BACKEND=backend, CARGO_TERM_COLOR="never",
               RUSTFLAGS="--cfg emuella_platform_test")
    print(f"EMUELLA_J2K_HT_BACKEND={backend}", *command, flush=True)
    result = subprocess.run(command, cwd=ROOT, env=env, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace")
    print(result.stdout, end="", flush=True)
    result.check_returncode()
    lines = result.stdout.splitlines()
    require_test(lines, name)
    return lines


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("architecture", choices=BACKENDS)
    parser.add_argument("--emulated", action="store_true", help="Linux aarch64 with a Cargo runner")
    args = parser.parse_args()
    compiler = subprocess.check_output(["rustc", "-Vv"], cwd=ROOT, text=True)
    print(compiler, end="")
    host = next(line.removeprefix("host: ") for line in compiler.splitlines() if line.startswith("host: "))
    target = "aarch64-unknown-linux-gnu" if args.emulated else host
    runner = os.environ.get(f"CARGO_TARGET_{target.upper().replace('-', '_')}_RUNNER")
    if target.split("-")[0] != args.architecture or args.emulated != bool(runner):
        parser.error("require the specified native host or an explicit Linux aarch64 emulator")
    mode = f"emulated (functional only) via {runner}" if args.emulated else "native"
    print(f"{target} {mode}, RUSTFLAGS='--cfg emuella_platform_test'")
    for backend in BACKENDS[args.architecture]:
        lines = run_test(target, backend, "accel", "platform::kernels", ignored=True)
        if not any(line.startswith(f"qualified {backend} ") for line in lines):
            raise ValueError(f"missing kernel qualification for {backend}")
    for backend in ("scalar", *BACKENDS[args.architecture]):
        lines = run_test(target, backend, "platform", "platform_streams", ignored=True)
        require_streams(lines, backend)

    run_test(target, "auto", "part1_source_index",
             "different_windows_reuse_headers_and_read_only_their_selected_tile_payload")
    run_test(target, "auto", "part1_source_index",
             "indexed_full_reduced_and_cross_tile_windows_match_one_shot_and_recover_after_io_failure")
    run_test(target, "auto", "lossless_parallel",
             "ordered_bounded_batches_preserve_bytes_layouts_samples_and_budgets")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(f"Platform qualification failed: {error}")
