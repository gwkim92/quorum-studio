#!/usr/bin/env python3
"""Update an existing per-user Quorum LaunchAgent. Keep the host app immutable."""
import fcntl
import hashlib
import http.client
import json
import os
from pathlib import Path
import plistlib
import shutil
import subprocess as sp
import sys
import tempfile
import time

SUPPORT = Path.home() / "Library/Application Support"
ROOT = SUPPORT / "Quorum Studio"
DATA = SUPPORT / "Quorum Native"
APP = ROOT / "Quorum Host.app"
LAUNCHER = APP / "Contents/MacOS/Quorum Host"
CHANNEL = ROOT / "host-release.json"
LABEL = "com.woody.hablyu"
PLIST = Path.home() / f"Library/LaunchAgents/{LABEL}.plist"
DOMAIN = f"gui/{os.getuid()}"
SERVICE = f"{DOMAIN}/{LABEL}"
IDENTITY = "studio.quorum.host"
BIN = Path(__file__).resolve().parents[1] / "target/release"


def require(value, message):
    if not value:
        raise RuntimeError(message)


def digest(path):
    with path.open("rb") as f:
        result = hashlib.sha256()
        for part in iter(lambda: f.read(1024 * 1024), b""):
            result.update(part)
        return result.hexdigest()


def private(path):
    st = path.lstat()
    require(path.is_dir() and not path.is_symlink() and st.st_uid == os.getuid()
            and st.st_mode & 0o077 == 0, f"Expected a private directory at {path}")


def write(path, content):
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as f:
        f.write(content)
        f.flush()
        os.fsync(f.fileno())
    os.replace(f.name, path)


def install_launcher():
    if not APP.exists():
        with tempfile.TemporaryDirectory(dir=ROOT) as tmp:
            staged = Path(tmp) / APP.name
            dest = staged / LAUNCHER.relative_to(APP)
            dest.parent.mkdir(parents=True)
            shutil.copyfile(BIN / "quorum-host", dest)
            dest.chmod(0o700)
            info = dict(CFBundleIdentifier=IDENTITY, CFBundleExecutable=dest.name,
                        CFBundleName="Quorum Host", CFBundleDisplayName="Quorum Host",
                        CFBundleVersion="1", CFBundleShortVersionString="1.0",
                        CFBundlePackageType="APPL", LSBackgroundOnly=True,
                        NSDocumentsFolderUsageDescription="Quorum uses the projects you opened in Documents to run and verify your work.")
            (staged / "Contents/Info.plist").write_bytes(plistlib.dumps(info))
            ko = staged / "Contents/Resources/ko.lproj"
            ko.mkdir(parents=True)
            (ko / "InfoPlist.strings").write_bytes(plistlib.dumps({
                "NSDocumentsFolderUsageDescription": "쿠우룸에서 선택한 문서 폴더의 프로젝트를 열고 작업을 실행·검증합니다."
            }, fmt=plistlib.FMT_BINARY))
            sp.run(["/usr/bin/codesign", "--sign", "-", "--options", "runtime",
                    "--identifier", IDENTITY, str(staged)], check=True)
            staged.rename(APP)
    require(LAUNCHER.resolve() == LAUNCHER and LAUNCHER.is_file(), "Invalid host app")
    sp.run(["/usr/bin/codesign", "--verify", "--strict", "-R=identifier \"" + IDENTITY + "\"",
            str(APP)], check=True)
    return digest(LAUNCHER)


def stage_engine():
    src = BIN / "quorum-native"
    require(src.is_file() and not src.is_symlink(), "Build quorum-native in target/release first")
    sha = digest(src)
    tag = "sha256-" + sha
    releases = ROOT / "releases"
    releases.mkdir(exist_ok=True, mode=0o700)
    private(releases)
    release = releases / tag
    if not release.exists():
        with tempfile.TemporaryDirectory(dir=releases) as tmp:
            staged = Path(tmp) / tag
            staged.mkdir(mode=0o700)
            item = staged / "quorum-native"
            shutil.copyfile(src, item)
            item.chmod(0o700)
            staged.rename(release)
    private(release)
    exe = release / "quorum-native"
    require(not exe.is_symlink() and exe.is_file() and digest(exe) == sha, "Bad engine digest")
    sp.run(["/usr/bin/codesign", "--verify", "--strict", str(exe)], check=True)
    return {"release": tag, "sha256": sha}


def service_port():
    # Match installed::bootstrap::port_override, not the caller's environment.
    env = plistlib.loads(PLIST.read_bytes()).get("EnvironmentVariables", {})
    override = env.get("PORT", "")
    port = json.loads((DATA / "host.json").read_bytes()).get("port", 4387)
    if override != "":
        require(isinstance(override, str) and override.isascii() and override.isdecimal(),
                "Invalid LaunchAgent PORT")
        port = int(override)
    require(type(port) is int and 1024 <= port <= 65535,
            "A fixed Quorum port is required to check for active work")
    return port


def version():
    c = http.client.HTTPConnection("127.0.0.1", service_port(), timeout=4)
    try:
        c.request("GET", "/api/version")
        r = c.getresponse()
        require(r.status == 200, "Host status unavailable")
        v = json.loads(r.read())
        require(v["engine"] == "quorum-native", "Unexpected service")
        return v
    finally:
        c.close()


def idle():
    v = version()
    require(v["runningRooms"] == 0 and v["runningTerminals"] == 0, "Quorum is busy")
    for p in (DATA / "projects").glob("*/native-rooms.json"):
        for r in json.loads(p.read_bytes())["rooms"]:
            require((r.get("nativeRun") or {}).get("status") != "running", "Active run")
            for key in ["automations", "scheduled", "transfers", "jobs"]:
                require(not any(x.get("status") in ("running", "starting", "transferring")
                                for x in (r.get(key) or []) if isinstance(x, dict)), "Active " + key)
    return v


def snapshot():
    root = ROOT / "release-backups"
    root.mkdir(mode=0o700, exist_ok=True)
    private(root)
    backup = Path(tempfile.mkdtemp(prefix=time.strftime("%Y%m%d-host-"), dir=root))
    shutil.copyfile(PLIST, backup / "previous.plist")
    if CHANNEL.exists():
        shutil.copyfile(CHANNEL, backup / CHANNEL.name)
    sp.run(["/bin/cp", "-cRp", str(DATA), str(backup / "data")], check=True)
    print("Backup", backup, flush=True)
    return backup


def configuration():
    p = plistlib.loads(PLIST.read_bytes())
    args = p["ProgramArguments"]
    require(p.get("Label") == LABEL and not p.get("Program"), "Unexpected launch agent")
    legacy = (len(args) == 3 and args[1:] == ["host", str(DATA)]
              and Path(args[0]).name == "quorum-native"
              and Path(args[0]).parent.parent == ROOT / "releases")
    require(legacy or args == [str(LAUNCHER)], "Unexpected launch arguments")
    p.update(ProgramArguments=[str(LAUNCHER)], WorkingDirectory=str(ROOT),
             AssociatedBundleIdentifiers=[IDENTITY])
    return plistlib.dumps(p)


def stopped():
    return sp.run(["launchctl", "print", SERVICE], stdout=sp.DEVNULL,
                  stderr=sp.DEVNULL).returncode != 0


def wait_stopped(pid):
    for _ in range(120):
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            if stopped():
                return
        time.sleep(0.15)
    raise RuntimeError("Previous Quorum Host is still shutting down")


def restore(backup):
    require(stopped(), "Refusing to restore over a loaded service")
    previous = backup / CHANNEL.name
    if previous.exists():
        write(CHANNEL, previous.read_bytes())
    else:
        CHANNEL.unlink(missing_ok=True)
    write(PLIST, (backup / "previous.plist").read_bytes())
    sp.run(["launchctl", "bootstrap", DOMAIN, str(PLIST)], check=True)


def activate(engine, config, backup):
    require(stopped(), "Old service still loaded")
    try:
        write(CHANNEL, json.dumps(engine).encode())
        write(PLIST, config)
        sp.run(["launchctl", "bootstrap", DOMAIN, str(PLIST)], check=True)
    except Exception:
        if stopped():
            restore(backup)
        raise

    first = None
    for _ in range(50):
        try:
            v = version()
        except TimeoutError:
            # An initial privacy prompt can hold a filesystem operation open.
            # A timeout does not establish that the engine failed.
            raise RuntimeError("Quorum Host is still starting. Check macOS permission prompts.") from None
        except (ConnectionError, http.client.HTTPException):
            time.sleep(0.2)
            continue
        require(v["runtimeVersion"].endswith("+" + engine["sha256"][:12]), "Unexpected runtime")
        if first == v["startedAt"]:
            print("Running", v["runtimeVersion"], v["version"])
            return
        first = v["startedAt"]
        time.sleep(4)

    # Roll back a failed start only if the service never became reachable and
    # launchd confirms it has exited. Never interrupt a live or busy engine.
    if first is None:
        state = sp.run(["launchctl", "print", SERVICE], text=True, stdout=sp.PIPE,
                       stderr=sp.DEVNULL)
        lines = {line.strip() for line in state.stdout.splitlines()}
        if state.returncode == 0 and "state = waiting" in lines and not any(
                line.startswith("pid = ") for line in lines):
            sp.run(["launchctl", "bootout", SERVICE], check=True)
        if stopped():
            restore(backup)
            raise RuntimeError("Engine failed to start. Previous launch configuration restored.")
    raise RuntimeError("Could not verify startup. Check Quorum Host and macOS permission prompts.")


def update():
    for folder in (ROOT, DATA):
        private(folder)
    with (ROOT / "update.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        config = configuration()
        engine = stage_engine()
        print("Quorum Host SHA-256", install_launcher(), flush=True)
        before = idle()
        if (CHANNEL.is_file() and json.loads(CHANNEL.read_bytes()) == engine
                and before["runtimeVersion"].endswith("+" + engine["sha256"][:12])
                and plistlib.loads(PLIST.read_bytes()) == plistlib.loads(config)):
            print("Already up to date")
            return
        backup = snapshot()
        pid = int((DATA / "host.pid").read_text())
        require(idle()["startedAt"] == before["startedAt"], "Host changed during backup")
        sp.run(["launchctl", "bootout", SERVICE], check=True)
        wait_stopped(pid)
        activate(engine, config, backup)


if __name__ == "__main__":
    require(sys.platform == "darwin" and os.getuid() != 0, "Run as the signed-in Mac user")
    os.umask(0o077)
    update()
