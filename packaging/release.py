"""Generate and verify one release bundle without executing downloaded files."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tomllib


def output(*command):
    return subprocess.check_output(command, text=True).strip()


def digest(data):
    return hashlib.sha256(data).hexdigest()


def require(condition, message):
    if not condition:
        raise SystemExit(message)


manifest = "ai-cli-manager.plg"
beta = "ai-cli-manager-beta.plg"
tools = {
    "rustc": ["rustc", "-V"],
    "cargo": ["cargo", "-V"],
    "cc": [
        os.environ.get("CC_x86_64_unknown_linux_musl", "musl-gcc"),
        "-dumpfullversion",
    ],
    "ld": ["ld", "-v"],
    "tar": ["tar", "--version"],
    "xz": ["xz", "--version"],
}


def bundle(directory, commit, version, archive, build=False):
    def read(path):
        if build or commit == output("git", "rev-parse", "HEAD"):
            return Path(path).read_bytes()
        return subprocess.check_output(["git", "show", f"{commit}:{path}"])

    package = directory / archive
    require(package.is_file() and not package.is_symlink(), "Missing regular package")
    checksum = digest(package.read_bytes())
    template = read("packaging/ai-cli-manager.plg.in").decode()
    template = template.replace("@VERSION@", version).replace("@SHA256@", checksum)
    for name, prefix in [(manifest, ""), (beta, "beta/")]:
        expected = template.replace("@CHANNEL@", prefix).encode()
        if build:
            (directory / name).write_bytes(expected)
        require((directory / name).read_bytes() == expected, f"Wrong manifest: {name}")

    source = {
        "version": version,
        "commit": commit,
        "target": "x86_64-unknown-linux-musl",
        "epoch": int(output("git", "log", "-1", "--format=%ct", commit)),
        "lock_sha256": digest(read("Cargo.lock")),
        "package_sha256": checksum,
    }
    provenance = directory / "provenance.json"
    if build:
        versions = {name: output(*args).splitlines()[0] for name, args in tools.items()}
        dirty = bool(output("git", "status", "--porcelain", "--untracked-files=normal"))
        record = dict(
            source, tools=versions, dirty=dirty, run=os.getenv("GITHUB_RUN_ID")
        )
        provenance.write_text(json.dumps(record, indent=2, sort_keys=True) + "\n")
    record = json.loads(provenance.read_bytes())
    require(all(record.get(k) == v for k, v in source.items()), "Provenance mismatch")
    require(set(record["tools"]) == set(tools), "Missing build tool record")
    sums = "".join(
        f"{digest((directory / name).read_bytes())}  {name}\n"
        for name in (archive, manifest, beta, "provenance.json")
    ).encode()
    if build:
        (directory / "SHA256SUMS").write_bytes(sums)
    require(
        (directory / "SHA256SUMS").read_bytes() == sums, "Invalid checksum inventory"
    )
    return digest(sums), record


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["build", "verify", "beta", "stable"])
    parser.add_argument("directory", type=Path)
    parser.add_argument("--digest")
    parser.add_argument("--source")
    args = parser.parse_args()
    folder = args.directory
    promote = args.action in ("beta", "stable")
    commit = output("git", "rev-parse", "HEAD")
    if args.source:
        require(
            promote and re.fullmatch("[0-9a-f]{40}", args.source),
            "Invalid candidate commit",
        )
        commit = args.source
    cargo = (
        output("git", "show", f"{commit}:Cargo.toml")
        if promote
        else Path("Cargo.toml").read_text()
    )
    version = tomllib.loads(cargo)["package"]["version"]
    require(re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version), "Invalid version")
    archive = f"ai-cli-manager-{version}-x86_64-1.txz"
    if promote:
        require(
            args.digest and re.fullmatch("[0-9a-f]{64}", args.digest),
            "Supply reviewed SHA256SUMS digest",
        )
        require(not output("git", "status", "--porcelain"), "Use a clean checkout")
        require(not folder.exists(), "Download into a new directory")
        tag = "v" + version
        info = json.loads(
            output(
                "gh",
                "release",
                "view",
                tag,
                "--json",
                "isDraft,isPrerelease,targetCommitish,tagName,assets",
            )
        )
        require(
            info["tagName"] == tag and info["isPrerelease"] is True, "Wrong prerelease"
        )
        require(info["isDraft"] == (args.action == "beta"), "Wrong promotion stage")
        require(info["targetCommitish"] == commit, "Wrong target commit")
        require(
            sorted(a["name"] for a in info["assets"])
            == sorted([archive, manifest, beta, "provenance.json", "SHA256SUMS"]),
            "Unexpected assets",
        )
        refs = output(
            "git",
            "ls-remote",
            "--tags",
            "origin",
            f"refs/tags/{tag}",
            f"refs/tags/{tag}^{{}}",
        )
        if args.action == "beta":
            require(not refs, "Tag already exists")
        else:
            require(
                refs and refs.splitlines()[-1].split()[0] == commit,
                "Wrong published tag",
            )
        output("gh", "release", "download", tag, "--dir", str(folder))
    fingerprint, record = bundle(
        folder, commit, version, archive, args.action == "build"
    )
    if promote:
        require(fingerprint == args.digest, "Not the tested bundle")
        require(
            record["dirty"] is False
            and isinstance(record["run"], str)
            and re.fullmatch("[0-9]+", record["run"]),
            "Require a clean Actions build",
        )
        run = json.loads(
            output("gh", "api", "repos/{owner}/{repo}/actions/runs/" + record["run"])
        )
        require(
            run["head_sha"] == commit
            and run["head_branch"] == "main"
            and run["path"] == ".github/workflows/release.yml"
            and run["event"] == "workflow_dispatch"
            and run["conclusion"] == "success",
            "Wrong Development run",
        )
        name = beta if args.action == "beta" else manifest
        print(f"Verified {args.action} candidate: {folder / name}")
    print(f"SHA256SUMS digest: {fingerprint}")


if __name__ == "__main__":
    main()
