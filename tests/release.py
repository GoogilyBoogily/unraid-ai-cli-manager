"""Exercise the real promotion CLI with a disposable Git origin and fake GitHub."""

import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib
import xml.etree.ElementTree as XML


def run(*args, success=True):
    result = subprocess.run(args, capture_output=True, text=True)
    assert (result.returncode == 0) == success, (args, result.stdout, result.stderr)
    return result.stdout.strip()


root = Path.cwd()
with tempfile.TemporaryDirectory() as temporary:
    lab = Path(temporary)
    repo = lab / "source"
    repo.mkdir()
    os.chdir(repo)
    for name in [
        "Cargo.toml",
        "Cargo.lock",
        "packaging/ai-cli-manager.plg.in",
        "packaging/release.py",
    ]:
        Path(name).parent.mkdir(exist_ok=True)
        shutil.copyfile(root / name, name)
    run("git", "init", "-q")
    run("git", "add", ".")
    run(
        "git",
        "-c",
        "user.name=Lab",
        "-c",
        "user.email=fixture@example.invalid",
        "commit",
        "--no-gpg-sign",
        "-qm",
        "fixture",
    )
    run("git", "remote", "add", "origin", str(repo))
    commit = run("git", "rev-parse", "HEAD")
    version = tomllib.loads(Path("Cargo.toml").read_text())["package"]["version"]
    tag = "v" + version
    bundle = lab / "bundle"
    bundle.mkdir()
    os.environ.update(
        GITHUB_RUN_ID="123", PATH=f"{lab}:{os.environ['PATH']}", BUNDLE=str(bundle)
    )
    gh = lab / "gh"
    gh.write_text("""#!/bin/sh
case "$1 $2" in
  'release view') cat "$BUNDLE/../release" ;;
  'release download') cp -r "$BUNDLE" "$5" ;;
  'api repos/{owner}/{repo}/actions/runs/123') cat "$BUNDLE/../run" ;;
  *) exit 1 ;;
esac
""")
    gh.chmod(0o700)
    package = bundle / f"ai-cli-manager-{version}-x86_64-1.txz"
    package.write_bytes(b"fixture")
    tool = ["python3", "packaging/release.py"]
    run(*tool, "build", bundle)
    sums = hashlib.sha256((bundle / "SHA256SUMS").read_bytes()).hexdigest()
    for suffix, channel in [("", ""), ("-beta", "beta/")]:
        manifest = XML.parse(bundle / f"ai-cli-manager{suffix}.plg").getroot()
        assert manifest.attrib["pluginURL"].endswith(
            "/main/" + channel + "ai-cli-manager.plg"
        )
        assert (
            manifest.findtext("FILE/SHA256")
            == hashlib.sha256(package.read_bytes()).hexdigest()
        )
        assert manifest.findtext("FILE/URL").endswith(f"/{tag}/{package.name}")
    info = dict(
        tagName=tag,
        isDraft=True,
        isPrerelease=True,
        targetCommitish=commit,
        assets=[dict(name=p.name) for p in bundle.iterdir()],
    )
    evidence = dict(
        head_sha=commit,
        head_branch="main",
        path=".github/workflows/release.yml",
        event="workflow_dispatch",
        conclusion="success",
    )

    def check(channel="beta", success=False, expected=sums):
        (lab / "release").write_text(json.dumps(info))
        (lab / "run").write_text(json.dumps(evidence))
        with tempfile.TemporaryDirectory(dir=lab) as target:
            run(
                *tool,
                channel,
                Path(target) / "download",
                "--source",
                commit,
                "--digest",
                expected,
                success=success,
            )

    check(success=True)
    check(expected="0" * 64)
    evidence["conclusion"] = "failure"
    check()
    evidence["conclusion"] = "success"
    info["targetCommitish"] = "main"
    check()
    info["targetCommitish"] = commit
    for file in bundle.iterdir():
        data = file.read_bytes()
        file.write_bytes(data + b"tampered")
        check()
        file.write_bytes(data)
    info["isDraft"] = False
    check("stable")
    run("git", "tag", tag)
    run(
        "git",
        "-c",
        "user.name=Lab",
        "-c",
        "user.email=fixture@example.invalid",
        "commit",
        "--no-gpg-sign",
        "--allow-empty",
        "-qm",
        "later",
    )
    check("stable", True)
    info["isDraft"] = True
    check()
