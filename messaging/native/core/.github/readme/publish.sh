#!/usr/bin/env bash
# Puts the pictures results.mjs drew on the branch readme-status: only those three files, never the source.
set -euo pipefail
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
cp "$1"/{latest.json,core.svg,core-mobile.svg} "$dir/"
cd "$dir"
git init --quiet --initial-branch=readme-status
git remote add origin https://github.com/UplinkMessenger/core.git
if [[ -n $(git ls-remote --heads origin refs/heads/readme-status) ]]; then
  git fetch --quiet --depth=1 origin refs/heads/readme-status
  git update-ref refs/heads/readme-status FETCH_HEAD
fi
git add -- latest.json core.svg core-mobile.svg
git config user.name "github-actions[bot]"
git config user.email "41898282+github-actions[bot]@users.noreply.github.com"
git commit --quiet -m "Refresh the test results from run ${GITHUB_RUN_ID:?}"
git -c credential.helper= -c 'credential.helper=!gh auth git-credential' push --quiet origin HEAD:refs/heads/readme-status
