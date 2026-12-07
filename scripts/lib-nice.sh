#!/usr/bin/env bash
# Sourced by the scripts that build or test. Defines NICE, the prefix every cargo /
# npm / node build or test run goes through so it never starves the desktop:
#   "${NICE[@]}" cargo build ...
# (nice -n 19 ionice -c3; empty where those tools don't exist). The limits in
# .cargo/config.toml (jobs, linker threads) apply on top. Never raise them.
# Don't prefix the long-running server itself: only builds and tests.
NICE=()
if command -v nice >/dev/null 2>&1; then NICE+=(nice -n 19); fi
if command -v ionice >/dev/null 2>&1; then NICE+=(ionice -c3); fi
