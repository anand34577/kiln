"""Validate a Kiln tag and assemble verified GitHub release assets."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess


def workspace_version():
    metadata = subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"]
    )
    return next(p["version"] for p in json.loads(metadata)["packages"]
                if p["name"] == "kiln-app")


def release_tag(env_tag, version):
    """The tag the assets are published under.

    A tag push has to match the workspace version exactly. A branch or manual
    run is a rehearsal, which uses the workspace version instead, so the same
    jobs can be exercised without a tag to publish.
    """
    expected = f"v{version}"
    if "+" in version:
        raise ValueError(f"Expected a plain version, got {version!r}")
    if env_tag.startswith("v") and env_tag != expected:
        raise ValueError(f"Expected tag {expected}, got {env_tag!r}")
    return expected


def check_tag(tag):
    return release_tag(tag, workspace_version())


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def assemble(folder, version, base):
    platforms = ["windows-x86_64", "linux-x86_64"]
    mac = [p for p in ("macos-aarch64", "macos-x86_64")
           if (folder / f"SHA256SUMS-{p}.txt").is_file()]
    if len(mac) != 1:
        raise ValueError("Expected exactly one macOS build")
    platforms.extend(mac)
    files = {}
    expected = set()
    for platform in platforms:
        windows = platform == "windows-x86_64"
        stem = f"kiln-{version}-{platform}"
        primary = stem + ("-setup.exe" if windows else ".tar.gz")
        assets = [primary, stem + ".zip"] if windows else [primary]
        sums = "SHA256SUMS-windows.txt" if windows else f"SHA256SUMS-{platform}.txt"
        expected.update([sums, *assets])
        lines = (folder / sums).read_text(encoding="utf-8-sig").splitlines()
        # sha256sum marks binary inputs with an asterisk on some hosts.
        lines = [line.replace(" *", "  ", 1) for line in lines]
        hashes = {}
        for name in assets:
            path = folder / name
            if not path.is_file() or path.stat().st_size == 0:
                raise ValueError(f"Missing or empty package: {name}")
            hashes[name] = digest(path)
        if sorted(lines) != sorted(f"{sha}  {name}" for name, sha in hashes.items()):
            raise ValueError(f"Checksum mismatch in {sums}")
        files[platform] = {"url": f"{base}/{primary}", "sha256": hashes[primary],
                           "size": (folder / primary).stat().st_size}
    if {p.name for p in folder.iterdir()} != expected:
        raise ValueError("Unexpected files in release staging area")
    feed = {"version": version, "notes": f"Kiln {version}", "files": files}
    (folder / "latest.json").write_text(json.dumps(feed, indent=2) + "\n", encoding="utf-8")
    expected.add("latest.json")
    (folder / "SHA256SUMS").write_text(
        "".join(f"{digest(folder / name)}  {name}\n" for name in sorted(expected)),
        encoding="utf-8", newline="\n"
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["check", "assemble"])
    arguments = parser.parse_args()
    version = workspace_version()
    tag = release_tag(os.environ.get("GITHUB_REF_NAME", ""), version)
    if arguments.action == "assemble":
        repo = os.environ["GITHUB_REPOSITORY"]
        assemble(Path("files"), version, f"https://github.com/{repo}/releases/download/{tag}")
