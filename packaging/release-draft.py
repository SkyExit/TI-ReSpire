from datetime import datetime
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
from zoneinfo import ZoneInfo


PACKAGE_FORMATS = {
    "windows-x64": "msi",
    "windows-arm64": "msi",
    "ubuntu-amd64": "deb",
    "fedora-x86_64": "rpm",
    "arch-x86_64": "pkg.tar.zst",
}

METADATA_ASSETS = (
    "SHA256SUMS",
    "SHA256SUMS.asc",
    "TI-ReSpire-signing-key.asc",
)


def workspace_version():
    metadata = subprocess.check_output(
        ["cargo", "metadata", "--no-deps", "--format-version", "1", "--locked"],
        text=True,
        encoding="utf-8",
    )
    return next(
        package["version"]
        for package in json.loads(metadata)["packages"]
        if package["name"] == "ti-respire"
    )


def expected_asset_names(version):
    package_names = [
        f"TI-ReSpire-{version}-{platform}.{extension}"
        for platform, extension in PACKAGE_FORMATS.items()
    ]
    signature_names = [
        f"TI-ReSpire-{version}-arch-x86_64.pkg.tar.zst.sig",
    ]
    managed_names = set(package_names) | set(signature_names) | set(METADATA_ASSETS)
    return package_names, signature_names, managed_names


def stage_packages(artifacts_dir, staging_dir, version):
    staging_dir.mkdir(parents=True, exist_ok=True)
    packages = []
    for platform, extension in PACKAGE_FORMATS.items():
        name = f"TI-ReSpire-{version}-{platform}.{extension}"
        matches = list((artifacts_dir / platform).glob(f"*.{extension}"))
        if len(matches) > 1:
            raise RuntimeError(f"Expected a single {platform} package, found {len(matches)}")
        if matches:
            target = staging_dir / name
            if matches[0].resolve() != target.resolve():
                shutil.move(str(matches[0]), str(target))
            packages.append(target)
    return packages


def collect_staged_assets(staging_dir, version):
    package_names, signature_names, managed_names = expected_asset_names(version)
    packages = [staging_dir / name for name in package_names if (staging_dir / name).is_file()]
    signatures = [staging_dir / name for name in signature_names if (staging_dir / name).is_file()]
    metadata = [staging_dir / name for name in METADATA_ASSETS if (staging_dir / name).is_file()]
    return packages, signatures, metadata, managed_names


def gh_json(*args):
    return json.loads(subprocess.check_output(["gh", *args], text=True, encoding="utf-8"))


def patchnotes_for(tag):
    history = Path(__file__).resolve().parents[1] / "Patchnotes.md"
    for section in history.read_text(encoding="utf-8").split("\n## "):
        heading, _, body = section.partition("\n")
        if heading in {tag, f"{tag} (Unreleased)"}:
            if notes := body.strip():
                return notes
            break
    raise RuntimeError(f"Missing patch notes for {tag} in {history.name}")


def upload_release(staging_dir, version):
    packages, signatures, metadata, managed_names = collect_staged_assets(staging_dir, version)
    if not packages:
        print("No successful builds produced packages for the release.")
        return

    all_assets = [*packages, *signatures, *metadata]

    repository = f"repos/{os.environ['GH_REPO']}"
    commit = os.environ["GITHUB_SHA"]
    tag = f"v{version}"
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

    notes = patchnotes_for(tag)
    date = datetime.now(ZoneInfo("Europe/Berlin")).date().isoformat()
    title = f"{tag} ({date})"
    if draft is None:
        args = [
            "gh", "release", "create", tag, "--draft", "--target", commit, "--title", title,
            "--notes-file", "-",
        ]
        if "-" in version.split("+", 1)[0]:
            args.append("--prerelease")
        subprocess.run([*args, *all_assets], input=notes, encoding="utf-8", check=True)
        return

    edit_args = ["gh", "release", "edit", tag, "--notes-file", "-"]
    if refresh_draft:
        # Remove packages and verification files for the previous commit before changing the draft's target.
        for asset in draft["assets"]:
            if asset["name"] in managed_names:
                subprocess.run(
                    ["gh", "api", "--method", "DELETE", f"{repository}/releases/assets/{asset['id']}"],
                    check=True,
                )
        edit_args.extend(["--target", commit, "--title", title])
        assets_to_upload = all_assets
    else:
        uploaded = {asset["name"] for asset in draft["assets"] if asset["state"] == "uploaded"}
        new_packages = [asset for asset in [*packages, *signatures] if asset.name not in uploaded]
        if new_packages:
            assets_to_upload = [*new_packages, *metadata]
        else:
            assets_to_upload = [asset for asset in metadata if asset.name not in uploaded]

    if refresh_draft or (draft.get("body") or "").strip() != notes:
        subprocess.run(edit_args, input=notes, encoding="utf-8", check=True)

    if assets_to_upload:
        subprocess.run(["gh", "release", "upload", tag, "--clobber", *assets_to_upload], check=True)


def main(argv):
    if len(argv) == 3 and argv[0] == "stage":
        version = workspace_version()
        staged = stage_packages(Path(argv[1]), Path(argv[2]), version)
        print(f"Staged {len(staged)} package(s) for v{version}.")
        return
    if len(argv) == 2 and argv[0] == "upload":
        version = workspace_version()
        upload_release(Path(argv[1]), version)
        return
    if len(argv) == 1:
        version = workspace_version()
        directory = Path(argv[0])
        stage_packages(directory, directory, version)
        upload_release(directory, version)
        return
    raise SystemExit(
        "Usage: release-draft.py <artifacts-dir> | stage <artifacts-dir> <staging-dir> | upload <staging-dir>"
    )


if __name__ == "__main__":
    main(sys.argv[1:])
