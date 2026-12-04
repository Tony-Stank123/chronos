"""Prints the CHANGELOG section for one version, followed by install notes.

Usage: python scripts/release_notes.py 1.1.0
"""
import re
import sys
from pathlib import Path

sys.stdout.reconfigure(encoding="utf-8")
version = sys.argv[1].lstrip("v")
text = Path(__file__).resolve().parent.parent.joinpath("CHANGELOG.md").read_text(encoding="utf-8")
match = re.search(rf"^## \[{re.escape(version)}\][^\n]*\n(.*?)(?=^## \[|^\[[^\]]+\]: |\Z)", text, re.S | re.M)
if not match:
    sys.exit(f"CHANGELOG.md has no section for {version}")
print(match.group(1).strip())
print(
    """
### Install
Download `chronos.exe`, run it and press Enter on **Install Chronos on this PC**. No administrator rights are needed.

Windows SmartScreen may warn about an unsigned program: choose **More info › Run anyway**, or compare the file with `chronos.exe.sha256`."""
)
