#!/usr/bin/env bash
set -e
v=${GITHUB_REF_NAME#v}
sed -i -E "0,/\"version\": \"[^\"]*\"/s//\"version\": \"$v\"/" package.json src-tauri/tauri.conf.json
sed -i -E "0,/^version = \"[^\"]*\"/s//version = \"$v\"/" crates/core/Cargo.toml src-tauri/Cargo.toml
sed -i -E "s/^pkgver=.*/pkgver=$v/" packaging/arch/PKGBUILD
