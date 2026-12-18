from datetime import datetime
import json
import os
from pathlib import Path
import subprocess
import sys
from zoneinfo import ZoneInfo


PACKAGE_FORMATS = {
    "windows-x64": "msi",
    "windows-arm64": "msi",
    "ubuntu-amd64": "deb",
    "fedora-x86_64": "rpm",
    "arch-x86_64": "pkg.tar.zst",
    "macos-universal": "dmg",
}


def stage_packages(directory, version):
    packages = []
    release_names = set()
    for platform, extension in PACKAGE_FORMATS.items():
        name = f"TI-ReSpire-{version}-{platform}.{extension}"
        release_names.add(name)
        matches = list((directory / platform).glob(f"*.{extension}"))
        if len(matches) > 1:
            raise RuntimeError(f"Expected a single {platform} package, found {len(matches)}")
        if matches:
            packages.append(matches[0].replace(directory / name))
    return packages, release_names


def gh_json(*args):
    return json.loads(subprocess.check_output(["gh", *args], text=True, encoding="utf-8"))


def patchnotes_for(tag):
    root = Path(__file__).resolve().parents[1]
    history = root / "docs" / "Patchnotes.md"
    if not history.is_file():
        history = root / "Patchnotes.md"
    for section in history.read_text(encoding="utf-8").split("\n## "):
        heading, _, body = section.partition("\n")
        if heading in {tag, f"{tag} (Unreleased)"}:
            if notes := body.strip():
                return notes
            break
    raise RuntimeError(f"Missing patch notes for {tag} in {history.name}")


def upload_release(directory):
    metadata = subprocess.check_output(
        ["cargo", "metadata", "--no-deps", "--format-version", "1", "--locked"],
        text=True,
        encoding="utf-8",
    )
    version = next(
        package["version"]
        for package in json.loads(metadata)["packages"]
        if package["name"] == "ti-respire"
    )
    # The Quickfix trailer publishes a release for this commit without a version bump.
    quickfix = subprocess.check_output(
        ["git", "log", "-1", "--format=%(trailers:key=Quickfix,valueonly,unfold)"],
        text=True,
        encoding="utf-8",
    ).strip() == "yes"
    packages, release_names = stage_packages(directory, version)
    if quickfix and len(packages) != len(PACKAGE_FORMATS):
        missing = sorted(release_names.difference(package.name for package in packages))
        raise RuntimeError(f"Quickfix is missing required packages: {', '.join(missing)}")
    if not packages:
        print("No successful builds produced packages for the release.")
        return

    repository = f"repos/{os.environ['GH_REPO']}"
    commit = os.environ["GITHUB_SHA"]
    tag = f"v{version}+QF" if quickfix else f"v{version}"
    pages = gh_json("api", "--paginate", "--slurp", f"{repository}/releases?per_page=100")
    releases = [release for page in pages for release in page if release["tag_name"] == tag]
    if any(not release["draft"] for release in releases):
        print(f"{tag} has already been published.")
        return
    if len(releases) > 1:
        raise RuntimeError(f"Found multiple release drafts for {tag}")
    draft = releases[0] if releases else None
    refresh_draft = draft is not None and draft["target_commitish"] != commit

    if refresh_draft:
        ref = os.environ["GITHUB_REF"].removeprefix("refs/")
        if gh_json("api", f"{repository}/git/ref/{ref}")["object"]["sha"] != commit:
            print(f"A newer push has superseded this update to the {tag} draft.")
            return

    tag_refs = subprocess.check_output(
        ["git", "ls-remote", "--tags", "origin", f"refs/tags/{tag}", f"refs/tags/{tag}^{{}}"],
        text=True,
    ).splitlines()
    if tag_refs and tag_refs[-1].split()[0] != commit:
        raise RuntimeError(f"{tag} is already tagged at a different commit")

    notes = "" if quickfix else patchnotes_for(tag)
    notes_args = ["--notes", ""] if quickfix else ["--notes-file", "-"]
    date = datetime.now(ZoneInfo("Europe/Berlin")).date().isoformat()
    title = f"{tag} ({date})"
    if draft is None:
        args = [
            "gh", "release", "create", tag, "--draft", "--target", commit, "--title", title,
            *notes_args,
        ]
        if "-" in version.split("+", 1)[0]:
            args.append("--prerelease")
        subprocess.run([*args, *packages], input=notes, encoding="utf-8", check=True)
    else:
        edit_args = ["gh", "release", "edit", tag, *notes_args]
        if refresh_draft:
            # Remove packages for the previous commit before changing the draft's target.
            for asset in draft["assets"]:
                if asset["name"] in release_names:
                    subprocess.run(
                        ["gh", "api", "--method", "DELETE", f"{repository}/releases/assets/{asset['id']}"],
                        check=True,
                    )
            edit_args.extend(["--target", commit, "--title", title])
        else:
            uploaded = {asset["name"] for asset in draft["assets"] if asset["state"] == "uploaded"}
            packages = [package for package in packages if package.name not in uploaded]

        if refresh_draft or (draft.get("body") or "").strip() != notes:
            subprocess.run(edit_args, input=notes, encoding="utf-8", check=True)

        if packages:
            subprocess.run(["gh", "release", "upload", tag, "--clobber", *packages], check=True)

    if quickfix:
        subprocess.run(["gh", "release", "edit", tag, "--draft=false"], check=True)


if __name__ == "__main__":
    upload_release(Path(sys.argv[1]))
