#!/usr/bin/env bash
# Copyright 2025 Neuraville Inc.
# SPDX-License-Identifier: Apache-2.0
#
# Format all Rust code in feagi-core with rustfmt.
# CI only reports how many files need formatting, it does not fail because of them.

set -e

cd "${0%/*}/.."
cargo fmt --all
