#!/usr/bin/env python3
"""What has to be built, tried and published, seen from what is published already.

Each plugin has its own version: that of the release in which it last changed. The ones
that have not changed are published again as they are, without building them.

    scripts/plugins.py plan <ci|e2e|release>     what this commit needs
    scripts/plugins.py carry <platform> <folder> brings the published packages that stay
    scripts/plugins.py catalog <folder>          writes plugins.json, SHA256SUMS and the notes

`published/plugins.json` is the catalog of the last release. It is downloaded, and its
signature checked, when it is not there.
"""

import hashlib
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import tomllib
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
REPO = os.environ.get("GITHUB_REPOSITORY", "jigonzalez930209/ferret-official-plugin")
PUBLISHED = ROOT / "published" / "plugins.json"
FETCHED = []
PLATFORMS = {"linux-x86_64": "tar.gz", "windows-x86_64": "zip"}
# Every plugin has it. What it gains does not change those published, so it asks for no
# new versions; what does (a repair in it) needs the version of the plugins to go up.
SDK = "ferret-plugin-sdk"


def git(*args):
    return subprocess.run(["git", *args], cwd=ROOT, check=True, capture_output=True, encoding="utf-8").stdout


def number(version):
    return tuple(int(n) for n in version.split("."))


def fetch(url):
    if not url.startswith(f"https://github.com/{REPO}/releases/"):
        sys.exit(f"Not a package of this repository: {url}")
    with urllib.request.urlopen(url, timeout=120) as answer:
        return answer.read()


def published():
    """The last catalog, by plugin, and the tag it came with."""
    # One from the last time may be old: only the jobs of a run share it.
    if not (PUBLISHED.is_file() and (FETCHED or "GITHUB_ACTIONS" in os.environ)):
        base = f"https://github.com/{REPO}/releases/latest/download/plugins.json"
        catalog, signature = fetch(base), bytes.fromhex(fetch(base + ".sig").decode().strip())
        key = bytes.fromhex((ROOT / "packaging/plugin-key.pub").read_text(encoding="utf-8").strip())
        with tempfile.TemporaryDirectory() as folder:
            folder = pathlib.Path(folder)
            (folder / "key").write_bytes(bytes.fromhex("302a300506032b6570032100") + key)
            (folder / "sig").write_bytes(signature)
            (folder / "catalog").write_bytes(catalog)
            subprocess.run(
                ["openssl", "pkeyutl", "-verify", "-rawin", "-pubin", "-keyform", "DER", "-inkey", folder / "key",
                 "-sigfile", folder / "sig", "-in", folder / "catalog"],
                check=True, stdout=subprocess.DEVNULL)
        PUBLISHED.parent.mkdir(exist_ok=True)
        PUBLISHED.write_bytes(catalog)
        FETCHED.append(True)
    plugins = {p["id"]: p for p in json.loads(PUBLISHED.read_text(encoding="utf-8"))["plugins"]}
    tags = {a["url"].split("/")[-2] for p in plugins.values() for a in p["assets"].values()}
    if len(tags) != 1:
        sys.exit(f"The published catalog has packages of several releases: {sorted(tags)}")
    return plugins, tags.pop()


def ours():
    """The plugins of this checkout, by crate."""
    found = {}
    for path in sorted(ROOT.glob("crates/*/plugin.toml")):
        crate = path.parent.name
        found[crate] = tomllib.loads(path.read_text(encoding="utf-8"))
        for other in path.parent.glob("plugin.*.toml"):
            if tomllib.loads(other.read_text(encoding="utf-8"))["version"] != found[crate]["version"]:
                sys.exit(f"{crate}: plugin.toml and {other.name} have different versions")
    return found


def workspace():
    return tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))


def packages(lock):
    """The packages of a Cargo.lock, and those that each one needs."""
    listed = tomllib.loads(lock)["package"]
    by_name = {}
    for p in listed:
        by_name.setdefault(p["name"], []).append(p)
    # Ours are in it with the version of the workspace, which says nothing.
    identity = lambda p: (p["name"], p["version"], p["source"]) if "source" in p else (p["name"],)
    needs = {}
    for p in listed:
        needs[identity(p)] = []
        for wanted in p.get("dependencies", []):
            name, *version = wanted.split(" ")
            needs[identity(p)] += [identity(o) for o in by_name[name] if not version or o["version"] == version[0]]
    return needs


def reach(needs, crate):
    seen, left = set(), [(crate,)]
    while left:
        one = left.pop()
        if one not in seen:
            seen.add(one)
            left += needs.get(one, [])
    return seen


def changed_crates(tag, tests):
    """The crates with files that are not those of the tag."""
    names = git("diff", "--name-only", tag, "--", "crates").split("\n")
    return {n.split("/")[1] for n in names if n and (tests or n.split("/")[2] != "tests")}


def affected(tag):
    """The crates that are not the same as in the tag, or that use something that is not."""
    now = workspace()
    before = tomllib.loads(git("show", f"{tag}:Cargo.toml"))
    now["workspace"]["package"]["version"] = before["workspace"]["package"]["version"]
    every = sorted(p.parent.name for p in ROOT.glob("crates/*/Cargo.toml"))
    if now != before or git("diff", "--name-only", tag, "--", ".github/workflows/ci.yml"):
        return every
    files = changed_crates(tag, tests=True)
    old, new = packages(git("show", f"{tag}:Cargo.lock")), packages((ROOT / "Cargo.lock").read_text(encoding="utf-8"))
    result = []
    for crate in every:
        uses = reach(new, crate)
        if uses != reach(old, crate) or any(len(u) == 1 and u[0] in files for u in uses):
            result.append(crate)
    return result


def split(plugins, tag):
    """The plugins to build and those that stay, with what is wrong in their versions."""
    release = workspace()["workspace"]["package"]["version"]
    needs = packages((ROOT / "Cargo.lock").read_text(encoding="utf-8"))
    build, stay, wrong = [], [], []
    for crate, manifest in ours().items():
        name, version = manifest["id"], manifest["version"]
        before = plugins.get(name, {}).get("version")
        if version == before:
            files = changed_crates(f"v{before}", tests=False) - {SDK}
            touched = sorted(u[0] for u in reach(needs, crate) if len(u) == 1 and u[0] in files)
            if touched:
                wrong.append(f"{name} has changed since {before} ({', '.join(touched)}): "
                             f"put version {release} in its manifests")
            stay.append(crate)
        elif before and number(version) < number(before):
            wrong.append(f"{name} is {version}, and {before} is published")
        elif version != release:
            wrong.append(f"{name} is {version}, but the next release is {release} (Cargo.toml)")
        else:
            build.append(crate)
    if build and number(release) <= number(tag.lstrip("v")):
        wrong.append(f"{tag} is published: put a newer version in Cargo.toml")
    return build, stay, wrong


def api(path):
    answer = subprocess.run(["gh", "api", path], check=True, capture_output=True, encoding="utf-8")
    return json.loads(answer.stdout)


def passed_before(marker, workflow):
    """The run in which these very files passed, if there is one."""
    for artifact in api(f"repos/{REPO}/actions/artifacts?name={marker}")["artifacts"]:
        run = artifact["workflow_run"]
        # A fork can give its artifacts any name.
        if artifact["expired"] or run["head_repository_id"] != run["repository_id"]:
            continue
        run = api(f"repos/{REPO}/actions/runs/{run['id']}")
        if run["conclusion"] == "success" and run["path"] == f".github/workflows/{workflow}.yml":
            return str(run["id"])
    return ""


def tell(**outputs):
    for name, value in outputs.items():
        print(f"{name}={value}")
    if target := os.environ.get("GITHUB_OUTPUT"):
        with open(target, "a", encoding="utf-8") as out:
            out.writelines(f"{name}={value}\n" for name, value in outputs.items())


def summary(text):
    print(text)
    if target := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(target, "a", encoding="utf-8") as out:
            out.write(text + "\n")


def plan(kind):
    plugins, tag = published()
    build, stay, wrong = split(plugins, tag)
    if wrong:
        for each in wrong:
            print(f"::error::{each}")
        sys.exit(1)
    manifests = ours()
    named = lambda crates: ", ".join(f"{manifests[c]['id']} {manifests[c]['version']}" for c in crates) or "none"
    summary(f"- To build: {named(build)}\n- As published in {tag}: {named(stay)}")

    tree = git("rev-parse", "HEAD^{tree}").strip()
    workflow = "ci" if kind == "ci" else "e2e"
    marker = f"passed-{workflow}-{tree}" + ("" if kind == "ci" else f"-after-{tag}")
    # Asked for by hand, or each week: tried again though it passed.
    again = os.environ.get("AGAIN") == "true"
    before = "" if again or "GITHUB_ACTIONS" not in os.environ else passed_before(marker, workflow)
    if before:
        summary(f"- The same files passed already in run {before}")

    if kind == "release":
        release = "v" + workspace()["workspace"]["package"]["version"]
        if os.environ["GITHUB_REF_NAME"] != release:
            sys.exit(f"::error::The tag is {os.environ['GITHUB_REF_NAME']}, and Cargo.toml says {release}")
        if not build:
            sys.exit("::error::No plugin has a new version: there is nothing to publish")
        tell(run=before)
    elif kind == "ci":
        crates = [] if before else affected(tag)
        summary(f"- To check: {', '.join(crates) or 'none'}")
        tell(marker=marker, crates=" ".join(f"-p {c}" for c in crates))
    else:
        # With another Ferret, or other tests, those published are tried too.
        every = again or bool(git("diff", "--name-only", tag, "--", "e2e", ".github/workflows/e2e.yml").strip())
        needed = not before and (every or bool(build))
        what = "every plugin" if every else named(build)
        summary(f"- To try: {what if needed else 'none'}")
        tell(marker=marker, needed=str(needed).lower(),
             crates=" ".join(build),
             only="" if every else " ".join(manifests[c]["id"] for c in build))


def carry(platform, folder):
    plugins, tag = published()
    _, stay, _ = split(plugins, tag)
    manifests, folder = ours(), pathlib.Path(folder)
    folder.mkdir(parents=True, exist_ok=True)
    for crate in stay:
        asset = plugins[manifests[crate]["id"]]["assets"][platform]
        body = fetch(asset["url"])
        if hashlib.sha256(body).hexdigest() != asset["sha256"]:
            sys.exit(f"::error::{asset['url']} is not what the catalog says")
        (folder / asset["url"].split("/")[-1]).write_bytes(body)
    print(f"{len(stay)} packages of {tag}")


def catalog(folder):
    plugins, tag = published()
    build, _, wrong = split(plugins, tag)
    if wrong:
        sys.exit("\n".join(wrong))
    release = "v" + workspace()["workspace"]["package"]["version"]
    folder = pathlib.Path(folder)
    hashes = {f.name: hashlib.sha256(f.read_bytes()).hexdigest() for f in sorted(folder.iterdir())}
    listed, used = [], set()
    for crate, manifest in ours().items():
        name, assets = manifest["id"], {}
        for platform, extension in PLATFORMS.items():
            file = f"{name}-{manifest['version']}-{platform}.{extension}"
            if file not in hashes:
                sys.exit(f"::error::{file} is missing")
            if crate not in build and hashes[file] != plugins[name]["assets"][platform]["sha256"]:
                sys.exit(f"::error::{file} is not the one published")
            used.add(file)
            assets[platform] = {
                "url": f"https://github.com/{REPO}/releases/download/{release}/{file}",
                "sha256": hashes[file],
            }
        listed.append({
            "id": name,
            "name": manifest["name"],
            "version": manifest["version"],
            "description": manifest.get("description", ""),
            "extensions": [e for p in manifest.get("previewers", []) for e in p.get("extensions", [])],
            "assets": assets,
        })
    if extra := set(hashes) - used:
        sys.exit(f"::error::Nobody knows what these are: {sorted(extra)}")
    (folder / "plugins.json").write_text(json.dumps({"plugins": listed}, indent=2) + "\n", encoding="utf-8")
    (folder / "SHA256SUMS").write_text("".join(f"{h}  {f}\n" for f, h in hashes.items()), encoding="utf-8")
    news = [f"- **{p['name']}** {p['version']}" for p in listed if p["version"] == release[1:]]
    pathlib.Path("notes.md").write_text(
        "New versions in this release:\n\n" + "\n".join(news)
        + "\n\nThe other plugins are the same files as in the release before, with the version they had.\n",
        encoding="utf-8")


match sys.argv[1:]:
    case ["plan", "ci" | "e2e" | "release" as kind]:
        plan(kind)
    case ["carry", platform, folder] if platform in PLATFORMS:
        carry(platform, folder)
    case ["catalog", folder]:
        catalog(folder)
    case _:
        sys.exit(__doc__)
