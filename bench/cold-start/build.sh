#!/bin/sh
# Builds the bench app from an exact2 checkout as package dev.exact.bench.coldstart.<name>, a production release APK,
# into target/bench/cold-start/<name>.apk, so builds of several branches install side by side. One app directory
# serves every build, so a build after a switch of branch recompiles only what the switch changed.
#
#   bench/cold-start/build.sh <exact2 checkout> <name>
set -e
[ $# = 2 ] || { echo "usage: $0 <exact2 checkout> <name>" >&2; exit 2; }
case $2 in ''|*[!a-z0-9]*) echo "$0: a name is lowercase letters and digits, as a package name's part" >&2; exit 2;; esac
here=$(cd "$(dirname "$0")" && pwd)
checkout=$(cd "$1" && pwd)
out=$here/../../target/bench/cold-start
mkdir -p "$out/app"
cp "$here/app.json" "$here/app.contract" "$here/app.ts" "$out/app/"
perl -pi -e "s/dev\.exact\.bench\.coldstart/dev.exact.bench.coldstart.$2/g; s/\"Cold Start\"/\"Cold Start $2\"/g" "$out/app/app.json"
cd "$checkout"
EXACT_APP_DIR="$out/app" EXACT_UPDATE_TRUST=production bun scripts/agent-android.mjs build cold-start --apk --release --no-install
cp "$checkout/host/android/app/build/cold-start/outputs/apk/release/app-release.apk" "$out/$2.apk"
echo "$out/$2.apk"
