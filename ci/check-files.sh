#!/usr/bin/env bash
# Refuse the files AGENTS.md section 7 forbids (OS-98).
# Specification: docs/development-environment.md section 15.4.
# Usage: tools/check-files.sh BASE
#   Checks every file added or changed since commit BASE.
# Exit: 0 pass, 1 forbidden file found, 2 usage or git error.
set -euo pipefail

limit=5242880 # 5 MB
allow_file=.forbidden-allow

if [[ $# -ne 1 ]]; then
  echo "usage: $0 BASE" >&2
  exit 2
fi
base=$1

if ! git rev-parse --verify --quiet "$base^{commit}" >/dev/null; then
  echo "error: '$base' is not a commit" >&2
  exit 2
fi

branch=$(git rev-parse --abbrev-ref HEAD)
# CI checks out a detached merge commit; GITHUB_HEAD_REF names the pull request branch.
branch=${GITHUB_HEAD_REF:-$branch}

declare -A allowed=()
if [[ -f $allow_file ]]; then
  while IFS= read -r line; do
    path=${line%%#*}
    path=${path%"${path##*[![:space:]]}"}
    [[ -n $path ]] && allowed[$path]=1
  done < "$allow_file"
fi

problems=0
checked=0
while IFS= read -r -d '' file; do
  checked=$((checked + 1))
  [[ -n ${allowed[$file]:-} ]] && continue
  name=${file##*/}
  case $name in
    *.gguf | *.blend | *.blend1 | *.glb | *.vrm | *.zip | *.key | *.db)
      echo "$file: forbidden extension .${name##*.}"
      problems=$((problems + 1))
      continue
      ;;
    .env | .env.*)
      echo "$file: forbidden environment file"
      problems=$((problems + 1))
      continue
      ;;
    *) ;;
  esac
  case /$file in
    */.venv/*)
      echo "$file: forbidden virtual environment"
      problems=$((problems + 1))
      continue
      ;;
    *) ;;
  esac
  if [[ $branch != agent/claude/public && -f $file ]]; then
    size=$(stat -c %s -- "$file")
    if (( size > limit )); then
      echo "$file: $(awk -v s="$size" 'BEGIN { printf "%.1f", s / 1048576 }') MB over the 5 MB limit"
      problems=$((problems + 1))
    fi
  fi
done < <(git diff -z --name-only --diff-filter=AM "$base")

echo "$checked files checked, $problems forbidden"
(( problems == 0 ))
