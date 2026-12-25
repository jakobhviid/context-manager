#!/usr/bin/env python3
"""Build Context Manager's page (jakob.hviid.phd/context-manager) for the latest release: every file in site/,
with {{version}}, {{published}} and {{release_url}} in index.html filled from the release, written into an output
folder to be served as it is. Standard library only.

    gh api repos/jakobhviid/context-manager/releases/latest > latest.json
    site/build.py latest.json OUTPUT

.github/workflows/pages.yml runs this on every push that changes site/, and release.yml calls that workflow after
each release, so the page always names the newest version. It stops, and the page in place stays, when the release
lacks a field or a placeholder is left unfilled.
"""

import json
import re
import shutil
import sys
from datetime import datetime
from pathlib import Path

SITE = Path(__file__).resolve().parent
# What stays in the repository: the builder itself and Python's cache.
SKIP = {"build.py", "__pycache__"}


def fields(release):
    """The values the page names, from a release as GitHub's API gives it."""
    published = datetime.fromisoformat(release["published_at"].replace("Z", "+00:00"))
    return {
        "version": release["tag_name"].removeprefix("v"),
        "published": f"{published.day} {published:%B %Y}",
        "release_url": release["html_url"],
    }


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    release = json.loads(Path(sys.argv[1]).read_text())
    if release.get("draft") or release.get("prerelease"):
        sys.exit("build.py: the release given is a draft or a pre-release; the page names published releases only")
    values = fields(release)
    output = Path(sys.argv[2])
    if output.exists():
        shutil.rmtree(output)
    shutil.copytree(SITE, output, ignore=lambda _, names: [n for n in names if n in SKIP])
    page = output / "index.html"
    text = re.sub(r"\{\{(\w+)\}\}", lambda m: values.get(m.group(1), m.group(0)), page.read_text())
    left = sorted(set(re.findall(r"\{\{\w+\}\}", text)))
    if left:
        sys.exit(f"build.py: index.html has placeholders with no value: {', '.join(left)}")
    page.write_text(text)
    print(f"built the page for {values['version']}, released {values['published']}, into {output}")


if __name__ == "__main__":
    main()
