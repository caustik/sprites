"""Build, check and package the Windows installer from a standalone Sprites checkout."""

import argparse
import ctypes
import json
import os
import re
import shutil
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TARGET = "x86_64-pc-windows-msvc"
BINARIES = ("sprites.exe", "sprites-shell.exe", "sprites_thumbnails.dll")


def writeNotices(packages, destination):
    parts = [(ROOT / name).read_text(encoding="utf-8") for name in ("NOTICE", "LICENSE-ART", "LICENSE-MIT", "LICENSE-APACHE")]
    parts.append("Third-party software")
    pattern = re.compile(r"^(LICEN[CS]E|COPYING|NOTICE|COPYRIGHT)([-_.]|$)", re.IGNORECASE)
    for package in sorted(packages, key=lambda p: (p["name"], p["version"])):
        if not package["source"]:
            continue
        folder = Path(package["manifest_path"]).parent
        files = sorted(path for path in folder.iterdir() if path.is_file() and pattern.match(path.name))
        if not files:
            raise ValueError(f"Review missing licence files for {package['name']} {package['version']}")
        parts.append(f"=== {package['name']} {package['version']} ({package['license']}) ===")
        for path in files:
            parts.extend((path.name, path.read_text(encoding="utf-8-sig")))
    destination.write_text("\n\n".join(parts) + "\n", encoding="utf-8")


def prepare(test):
    command = ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", TARGET]
    metadata = json.loads(subprocess.check_output(command, cwd=ROOT))
    app = next(p for p in metadata["packages"] if Path(p["manifest_path"]) == ROOT / "Cargo.toml")
    target = Path(metadata["target_directory"])
    release = target / TARGET / "release"
    stage = target / "installer" / "stage"
    payload = stage / "payload"

    # local installer builds also use only the bundled fixtures
    env = os.environ.copy()
    for name in ("SPRITES_CORPUS", "SPRITES_LIBRARY_PREVIEW"):
        env.pop(name, None)
    home = Path.home()
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join([
        "-Ctarget-feature=+crt-static",
        f"--remap-path-prefix={home}=home",
        f"--remap-path-prefix={env.get('CARGO_HOME', home / '.cargo')}=cargo",
        f"--remap-path-prefix={env.get('RUSTUP_HOME', home / '.rustup')}=rust",
        f"--remap-path-prefix={ROOT}=sprites",
        f"--remap-path-prefix={target}=build",
    ])
    options = ["--locked", "--release", "--target", TARGET]

    def artifacts(command, *args):
        args = ["cargo", command, *options, *args, "--message-format=json-render-diagnostics"]
        output = subprocess.check_output(args, cwd=ROOT, env=env)
        return list(map(json.loads, output.splitlines()))

    if test:
        subprocess.run(["cargo", "test", *options], cwd=ROOT, env=env, check=True)
        tests = artifacts("test", "--no-run")
        harness = next(
            m["executable"] for m in tests
            if m["reason"] == "compiler-artifact" and m["package_id"] == app["id"] and m["target"]["name"] == "installer"
        )

    # build last because Cargo can replace the release executable when compiling integration tests
    releaseMessages = artifacts("build")
    build = next(m for m in releaseMessages if m["reason"] == "build-script-executed" and m["package_id"] == app["id"])
    payload.mkdir(parents=True, exist_ok=True)
    for name in BINARIES:
        shutil.copyfile(release / name, payload / name)
    shutil.copyfile(Path(build["out_dir"]) / "pip.ico", payload / "pip.ico")

    # cargo metadata also includes test fixtures, such as the relay's temporary TLS router
    packages = {p["id"]: p for p in metadata["packages"]}
    built = {m["package_id"] for m in releaseMessages if m["reason"] == "compiler-artifact"}
    writeNotices((packages[key] for key in built), payload / "Notices.txt")

    # the installer job can run the trial without Cargo, even on a separate machine
    runner = stage / "installer-tests.exe"
    if test:
        shutil.copyfile(harness, runner)
    else:
        runner.unlink(missing_ok=True)
    return stage, app["version"]


def binaryVersion(path):
    api = ctypes.windll.version
    size = api.GetFileVersionInfoSizeW(str(path), None)
    if not size:
        raise ValueError(f"Missing version information in {path}")
    data = ctypes.create_string_buffer(size)
    if not api.GetFileVersionInfoW(str(path), 0, size, data):
        raise ctypes.WinError()

    def read(key):
        # the translation is defined in windows/sprites.rc
        value = ctypes.c_wchar_p()
        length = ctypes.c_uint()
        if not api.VerQueryValueW(data, rf"\StringFileInfo\040904b0\{key}", ctypes.byref(value), ctypes.byref(length)):
            raise ValueError(f"Missing {key} in {path}")
        return value.value

    if read("OriginalFilename") != path.name:
        raise ValueError(f"Unexpected original filename for {path}")
    return read("FileVersion")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--prepare-only", action="store_true", help="stop after staging the unsigned payload")
    mode.add_argument("--package", type=Path, metavar="STAGE", help="package a prepared directory without invoking Cargo")
    parser.add_argument("--test", action="store_true", help="run Release tests during preparation and isolated installer tests during packaging")
    parser.add_argument("--expect-version", help="require this version in all three binaries")
    parser.add_argument("--output", type=Path, help="destination for the compiled installer")
    args = parser.parse_args()
    if os.name != "nt":
        parser.error("building the Windows installer requires Windows")
    if args.prepare_only and args.output:
        parser.error("--output requires packaging")

    if args.package:
        stage = args.package.resolve(strict=True)
        cargoVersion = None
    else:
        stage, cargoVersion = prepare(args.test)
    payload = stage / "payload"
    version = binaryVersion(payload / BINARIES[0])
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
        parser.error(f"invalid installer version {version}")
    for expected in (cargoVersion, args.expect_version):
        if expected and version != expected:
            parser.error(f"built version {version} differs from expected version {expected}")
    for name in BINARIES[1:]:
        if binaryVersion(payload / name) != version:
            parser.error(f"{name} does not match version {version}")
    if args.prepare_only:
        print(stage)
        return

    runner = stage / "installer-tests.exe"
    output = args.output.resolve() if args.output else stage.parent / f"Sprites-{version}-x64-Setup.exe"
    if payload in output.parents or output == runner:
        parser.error("--output would overwrite the staged files")
    if args.test:
        if not runner.is_file():
            parser.error("prepare the installer with --test to include the test runner")
        subprocess.run([runner, "--ignored", "--nocapture"], cwd=ROOT, check=True)
    output.parent.mkdir(parents=True, exist_ok=True)
    options = ["/V2", "/WX", f"/DVERSION={version}", f"/DPAYLOAD={payload}", f"/DOUTPUT={output}"]
    subprocess.run(["makensis.exe", *options, "installer/sprites.nsi"], cwd=ROOT, check=True)
    print(output)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(str(error)) from None
