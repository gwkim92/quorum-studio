#!/usr/bin/env python3
"""Update an existing per-user Quorum LaunchAgent. Keep the host app immutable.

An agent that starts an engine outside of the default folders is updated in
place: its settings and its data folder stay, only the engine file changes.
"""
import fcntl
import hashlib
import http.client
import json
import os
from pathlib import Path
import plistlib
import re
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
ENGINE = "quorum-native"
# A release backup made by this installer, and how many of them stay.
BACKUP = re.compile(r"\d{8}-host-[a-z0-9_]{8}")
KEPT = 2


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
    # The settings can be a link into somebody's own folder. Keep it a link.
    if path.exists() and path.read_bytes() == content:
        return
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as f:
        f.write(content)
        f.flush()
        os.fsync(f.fileno())
    os.replace(f.name, path)


def agent():
    """The launch agent, its data folder, and the engine that it starts itself.

    There is no such engine in the default folders. There the launcher starts
    the release that the channel names."""
    p = plistlib.loads(PLIST.read_bytes())
    args = p.get("ProgramArguments") or []
    require(p.get("Label") == LABEL and not p.get("Program"), "Unexpected launch agent")
    if args == [str(LAUNCHER)]:
        return p, DATA, None
    require(len(args) == 3 and args[1] == "host" and Path(args[0]).name == ENGINE
            and Path(args[0]).is_absolute() and Path(args[2]).is_absolute(),
            "Unexpected launch arguments")
    engine, data = Path(args[0]), Path(args[2])
    if data == DATA and engine.parent.parent == ROOT / "releases":
        return p, DATA, None
    # A link stays a link. The program behind it is replaced.
    return p, data, engine.resolve()


def verify(exe):
    sp.run(["/usr/bin/codesign", "--verify", "--strict", str(exe)], check=True)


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


def built_engine():
    src = BIN / ENGINE
    require(src.is_file() and not src.is_symlink(), "Build quorum-native in target/release first")
    return src


def stage_engine():
    src = built_engine()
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
            item = staged / ENGINE
            shutil.copyfile(src, item)
            item.chmod(0o700)
            staged.rename(release)
    private(release)
    exe = release / ENGINE
    require(not exe.is_symlink() and exe.is_file() and digest(exe) == sha, "Bad engine digest")
    verify(exe)
    return {"release": tag, "sha256": sha}


def check_own_engine(engine):
    """Everything that could fail after the service has stopped is checked before."""
    require(engine.is_file() and engine.stat().st_uid == os.getuid()
            and os.access(engine.parent, os.W_OK), f"Cannot replace the engine at {engine}")
    src = built_engine()
    verify(src)
    if src.samefile(engine):
        print("The agent starts this build itself. There is no earlier engine to go back to.")
    return {"sha256": digest(src)}


def place(source, engine):
    """macOS stops a program whose file was changed in place, so this is a new file."""
    if source.samefile(engine):
        return
    with tempfile.TemporaryDirectory(dir=engine.parent) as tmp:
        staged = Path(tmp) / engine.name
        shutil.copyfile(source, staged)
        staged.chmod(engine.stat().st_mode & 0o777 | 0o700)
        os.replace(staged, engine)


def service_port():
    # Match installed::bootstrap::port_override, not the caller's environment.
    p, data, _ = agent()
    override = p.get("EnvironmentVariables", {}).get("PORT", "")
    port = json.loads((data / "host.json").read_bytes()).get("port", 4387)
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


def saved_rooms(data):
    for p in (data / "projects").glob("*/native-rooms.json"):
        try:
            yield from json.loads(p.read_bytes())["rooms"]
        except (OSError, ValueError, KeyError, TypeError):
            # The host cannot open these records either. Nothing runs in them.
            print("Unreadable records", p.parent.name, flush=True)


def idle():
    v = version()
    require(v["runningRooms"] == 0 and v["runningTerminals"] == 0, "Quorum is busy")
    for r in saved_rooms(agent()[1]):
        require((r.get("nativeRun") or {}).get("status") != "running", "Active run")
        for key in ["automations", "scheduled", "transfers", "jobs"]:
            require(not any(x.get("status") in ("running", "starting", "transferring")
                            for x in (r.get(key) or []) if isinstance(x, dict)), "Active " + key)
    return v


def discard(backup):
    """Copied folders can be read-only, such as those of package caches."""
    for folder, names, _ in os.walk(backup):
        for name in names:
            path = Path(folder, name)
            if not path.is_symlink():
                path.chmod(0o700)
    shutil.rmtree(backup)


def snapshot():
    _, data, engine = agent()
    root = ROOT / "release-backups"
    root.mkdir(mode=0o700, exist_ok=True)
    private(root)
    backup = Path(tempfile.mkdtemp(prefix=time.strftime("%Y%m%d-host-"), dir=root))
    try:
        shutil.copyfile(PLIST, backup / "previous.plist")
        if CHANNEL.exists():
            shutil.copyfile(CHANNEL, backup / CHANNEL.name)
        if engine and not engine.samefile(BIN / ENGINE):
            shutil.copyfile(engine, backup / ENGINE)
        sp.run(["/bin/cp", "-cRp", str(data), str(backup / "data")], check=True)
    except BaseException:
        discard(backup)
        raise
    print("Backup", backup, flush=True)
    return backup


def ours(backup):
    """Made by this installer, and nobody added anything since."""
    if not BACKUP.fullmatch(backup.name) or backup.is_symlink() or not backup.is_dir():
        return False
    names = {item.name for item in backup.iterdir()}
    return ({"previous.plist", "data"} <= names <= {"previous.plist", "data", CHANNEL.name, ENGINE}
            and backup.stat().st_uid == os.getuid())


def prune():
    """Every backup is a full copy of the data. Only the newest ones stay."""
    _, data, engine = agent()
    used = [path.resolve() for path in (data, engine) if path]
    made = filter(ours, (ROOT / "release-backups").resolve().iterdir())
    for old in sorted(made, key=lambda path: path.stat().st_birthtime, reverse=True)[KEPT:]:
        # Somebody may have gone back to a backup by starting from it.
        if any(path.is_relative_to(old) for path in used):
            continue
        try:
            discard(old)
            print("Removed backup", old, flush=True)
        except OSError as error:
            print("Could not remove backup", old, error, flush=True)


def configuration():
    p, _, engine = agent()
    if engine:
        return PLIST.read_bytes()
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
    own = agent()[2]
    if own and (backup / ENGINE).exists():
        place(backup / ENGINE, own)
    sp.run(["launchctl", "bootstrap", DOMAIN, str(PLIST)], check=True)


def activate(engine, config, backup):
    require(stopped(), "Old service still loaded")
    try:
        own = agent()[2]
        if own:
            place(BIN / ENGINE, own)
        else:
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


def current(engine, config, before):
    """Does the service run this engine with these settings already?"""
    own = agent()[2]
    if own:
        selected = digest(own) == engine["sha256"]
    else:
        selected = CHANNEL.is_file() and json.loads(CHANNEL.read_bytes()) == engine
    return (selected and before["runtimeVersion"].endswith("+" + engine["sha256"][:12])
            and plistlib.loads(PLIST.read_bytes()) == plistlib.loads(config))


def update():
    _, data, own = agent()
    ROOT.mkdir(mode=0o700, parents=True, exist_ok=True)
    for folder in (ROOT, data):
        private(folder)
    with (ROOT / "update.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        config = configuration()
        if own:
            engine = check_own_engine(own)
        else:
            engine = stage_engine()
            print("Quorum Host SHA-256", install_launcher(), flush=True)
        before = idle()
        if current(engine, config, before):
            print("Already up to date")
            return
        backup = snapshot()
        pid = int((data / "host.pid").read_text())
        require(idle()["startedAt"] == before["startedAt"], "Host changed during backup")
        sp.run(["launchctl", "bootout", SERVICE], check=True)
        wait_stopped(pid)
        activate(engine, config, backup)
        prune()


if __name__ == "__main__":
    require(sys.platform == "darwin" and os.getuid() != 0, "Run as the signed-in Mac user")
    os.umask(0o077)
    update()
