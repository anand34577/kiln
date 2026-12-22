"""Stage only reviewed public guides in the portable packages and installer."""
from pathlib import Path
import shutil
import sys

DOCS = Path(__file__).resolve().parents[1] / "docs"
GUIDES = (
    "ARCHITECTURE.md",
    "DEVELOPING.md",
    "FEATURE_ROADMAP.md",
    "mcp.md",
    "plugins.md",
    "quick-start.md",
    "releasing.md",
    "roadmap.md",
    "TECHNICAL_DECISIONS.md",
    "THIRD-PARTY.md",
    "UI_UX_GUIDELINES.md",
    "wiki/_Footer.md",
    "wiki/_Sidebar.md",
    "wiki/Boards-and-Cores.md",
    "wiki/Building-and-Uploading.md",
    "wiki/Changelog.md",
    "wiki/Debugging.md",
    "wiki/ESP32.md",
    "wiki/Getting-Started.md",
    "wiki/Home.md",
    "wiki/Libraries.md",
    "wiki/Memory-Serial-and-Plot.md",
    "wiki/Troubleshooting.md",
    "WORKBENCH.md",
)


def stage(destination, source=DOCS):
    root = destination / "docs"
    root.mkdir(parents=True, exist_ok=False)
    for name in GUIDES:
        guide = source / name
        if guide.is_symlink() or not guide.is_file() or not guide.resolve().is_relative_to(source.resolve()):
            raise ValueError(f"Missing or linked guide {name}")
        copy = root / name
        copy.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(guide, copy)


if __name__ == "__main__":
    stage(Path(sys.argv[1]))
