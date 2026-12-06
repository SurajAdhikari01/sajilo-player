#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 1 ]]; then
  echo "Usage: $0 <version>  (e.g. $0 0.2.0)" >&2
  exit 1
fi

VERSION="${1#v}"
if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "Invalid version '$VERSION' (expected X.Y.Z)" >&2
  exit 1
fi

if [[ -n "$(git status --porcelain)" ]]; then
  echo "Working tree has uncommitted changes. Commit or stash them first." >&2
  exit 1
fi

# Bump workspace version in root Cargo.toml
python3 -c "
from pathlib import Path
import re
p = Path('Cargo.toml')
text = p.read_text()
updated, n = re.subn(r'^version = \"[^\"]+\"', 'version = \"${VERSION}\"', text, count=1, flags=re.MULTILINE)
assert n == 1, 'could not find workspace version in Cargo.toml'
p.write_text(updated)
"

cargo check --workspace --quiet
git add Cargo.toml Cargo.lock
git commit -m "Release v${VERSION}"
git tag "v${VERSION}"
git push && git push origin "v${VERSION}"

echo "Triggered release v${VERSION} on GitHub Actions!"
