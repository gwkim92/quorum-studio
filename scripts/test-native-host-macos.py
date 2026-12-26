"""Run after building quorum-host and quorum-native. Never load a real LaunchAgent."""
import contextlib
import importlib
import io
import json
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

host = importlib.import_module("install-native-host-macos")


@unittest.skipUnless(sys.platform == "darwin", "requires codesign")
class Folders(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name).resolve()
        binary = root / "bin"
        binary.mkdir(mode=0o700)
        for exe in ("quorum-host", "quorum-native"):
            shutil.copy2(host.BIN / exe, binary / exe)
        app = root / "Quorum Host.app"
        data = root / "data"
        data.mkdir(mode=0o700)
        plist = root / "test.plist"
        plist.write_bytes(plistlib.dumps({
            "Label": host.LABEL, "EnvironmentVariables": {"PATH": "/usr/bin:/bin"},
            "ProgramArguments": [str(root / "releases/old/quorum-native"), "host", str(data)]
        }))
        locations = patch.multiple(host, ROOT=root, PLIST=plist, BIN=binary, DATA=data,
                                   LAUNCHER=app / host.LAUNCHER.relative_to(host.APP),
                                   APP=app, CHANNEL=root / "host-release.json")
        # No test looks into the keychain of the person who runs it.
        for part in (locations, patch.object(host, "signer", return_value=None)):
            part.start()
            self.addCleanup(part.stop)


class MacUpdate(Folders):
    def test_identity_survives_distinct_engines(self):
        identity = host.install_launcher()
        first = host.stage_engine()
        config = host.configuration()
        host.write(host.PLIST, config)
        # Change the identity of the test engine only.
        subprocess.run(["/usr/bin/codesign", "--force", "-s", "-", "-i",
                        "studio.quorum.test.update", str(host.BIN / "quorum-native")], check=True)
        second = host.stage_engine()
        self.assertNotEqual(first, second)
        (host.BIN / "quorum-host").unlink()
        self.assertEqual(identity, host.install_launcher())
        self.assertEqual(config, host.configuration())
        self.assertEqual(plistlib.loads(config)["ProgramArguments"], [str(host.LAUNCHER)])
        for item in (first, second):
            exe = host.ROOT / "releases" / item["release"] / "quorum-native"
            self.assertEqual(item["sha256"], host.digest(exe))

    def test_check_uses_the_service_port(self):
        config = host.DATA / "host.json"
        config.write_text("{}")
        with patch.dict(os.environ, {"PORT": "7000"}):
            self.assertEqual(host.service_port(), 4387)
        config.write_text('{"port": 4321}')
        self.assertEqual(host.service_port(), 4321)
        plist = plistlib.loads(host.PLIST.read_bytes())
        plist["EnvironmentVariables"]["PORT"] = "4999"
        host.PLIST.write_bytes(plistlib.dumps(plist))
        self.assertEqual(host.service_port(), 4999)
        for port in ("0", "1023", "65536", "invalid"):
            plist["EnvironmentVariables"]["PORT"] = port
            host.PLIST.write_bytes(plistlib.dumps(plist))
            with self.assertRaises(RuntimeError):
                host.service_port()

    def test_no_switch_during_work(self):
        with patch.object(host, "version", return_value={"runningRooms": 1, "runningTerminals": 0}), \
                patch.object(host, "snapshot") as snapshot:
            with self.assertRaisesRegex(RuntimeError, "busy"):
                host.idle()
            snapshot.assert_not_called()

    def test_bootstrap_failure_restores_previous_release(self):
        backup = host.ROOT / "backup"
        backup.mkdir()
        prev = host.PLIST.read_bytes()
        (backup / "previous.plist").write_bytes(prev)
        previous = json.dumps({"release": "previous"}).encode()
        (backup / host.CHANNEL.name).write_bytes(previous)
        with patch.object(host, "stopped", return_value=True), \
                patch.object(host.sp, "run", side_effect=[RuntimeError("failed"), None]) as launch:
            with self.assertRaisesRegex(RuntimeError, "failed"):
                host.activate({"release": "new"}, b"new", backup)
            self.assertEqual(launch.call_count, 2)
        self.assertEqual(host.PLIST.read_bytes(), prev)
        self.assertEqual(host.CHANNEL.read_bytes(), previous)


class Signing(unittest.TestCase):
    """With a stand-in for the keychain and for codesign."""

    MARK = "0123456789ABCDEF0123456789ABCDEF01234567"

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.exe = Path(tmp.name).resolve() / "quorum-native"
        self.exe.write_bytes(b"build")
        self.exe.chmod(0o755)
        self.listed, self.signs, self.works = f'  1) {self.MARK} "{host.SIGNER}" (NOT_TRUSTED)\n', [], True
        fake = patch.object(host.sp, "run", self.command)
        fake.start()
        self.addCleanup(fake.stop)

    def command(self, args, **options):
        if args[0] == "/usr/bin/security":
            return subprocess.CompletedProcess(args, 0, stdout=self.listed * 2 + "  2 identities found\n")
        self.assertEqual(args[0], "/usr/bin/codesign")
        path = Path(args[-1])
        if "--verify" in args:
            self.assertIn(f'certificate leaf = H"{self.MARK}"', args[3])
            return subprocess.CompletedProcess(args, 0 if path.read_bytes() == b"build signed" else 1)
        self.signs.append(args[args.index("--sign") + 1])
        if self.works:
            path.write_bytes(path.read_bytes() + b" signed")
        return subprocess.CompletedProcess(args, 0)

    def sign(self):
        with contextlib.redirect_stdout(io.StringIO()):
            host.sign(self.exe)

    def test_a_build_is_signed_once_and_as_a_new_file(self):
        before = self.exe.stat()
        self.sign()
        self.sign()
        self.assertEqual((self.exe.read_bytes(), self.signs), (b"build signed", [self.MARK]))
        self.assertNotEqual(self.exe.stat().st_ino, before.st_ino)
        self.assertEqual(self.exe.stat().st_mode, before.st_mode)

    def test_a_mac_without_the_certificate_signs_nothing(self):
        self.listed = f'  1) {self.MARK} "Apple Development: somebody"\n'
        self.sign()
        self.assertEqual((self.exe.read_bytes(), self.signs), (b"build", []))

    def test_a_signature_that_does_not_fit_changes_nothing(self):
        self.works = False
        with self.assertRaisesRegex(RuntimeError, "does not fit"):
            self.sign()
        self.assertEqual(self.exe.read_bytes(), b"build")

    def test_two_certificates_with_the_name_are_refused(self):
        self.listed += self.listed.replace("0123", "3210")
        with self.assertRaisesRegex(RuntimeError, "several certificates"):
            self.sign()
        self.assertEqual(self.signs, [])


class Service:
    """Stands in for launchd and for the host that it starts."""

    def __init__(self, test):
        self.starts, self.loaded, self.broken = 0, None, None
        self.refusal, self.asked = None, 0
        self.run = subprocess.run
        fakes = patch.multiple(host, version=self.version, stopped=lambda: not self.loaded,
                               wait_stopped=lambda pid: None)
        for fake in (fakes, patch.object(host.sp, "run", self.command),
                     patch.object(host.time, "sleep")):
            fake.start()
            test.addCleanup(fake.stop)
        self.start()

    def start(self):
        args = plistlib.loads(host.PLIST.read_bytes())["ProgramArguments"]
        if args == [str(host.LAUNCHER)]:
            release = json.loads(host.CHANNEL.read_bytes())["release"]
            args = [str(host.ROOT / "releases" / release / "quorum-native")]
        self.starts += 1
        self.loaded = host.digest(Path(args[0]))

    def command(self, args, **options):
        if args[1:] == ["computer-helper"]:
            self.asked += 1
            if self.refusal:
                return subprocess.CompletedProcess(args, 1, b"", self.refusal)
        if args[0] != "launchctl":
            return self.run(args, **options)
        if args[1] == "bootstrap":
            self.start()
        elif args[1] == "bootout":
            self.loaded = None
        waiting = "state = waiting" if self.loaded else ""
        return subprocess.CompletedProcess(args, 0 if self.loaded else 1, stdout=waiting)

    def version(self):
        if self.loaded in (None, self.broken):
            raise ConnectionRefusedError
        return {"engine": "quorum-native", "runningRooms": 0, "runningTerminals": 0,
                "runtimeVersion": "1.0.0+" + self.loaded[:12], "version": "1.0.0",
                "startedAt": self.starts}


class OwnFolders(Folders):
    """An agent whose engine and data are not in the default folders."""

    def setUp(self):
        super().setUp()
        self.tools = host.ROOT / "my tools"
        self.data = self.tools / "my data"
        for folder in (self.tools, self.data, self.data / "projects"):
            folder.mkdir(mode=0o700)
        self.engine = self.tools / "quorum-native"
        self.engine.write_bytes(b"earlier engine")
        (self.data / "host.json").write_text('{"port": 4321}')
        (self.data / "host.pid").write_text("1")
        store = self.data / "projects/a/native-rooms.json"
        store.parent.mkdir()
        store.write_text('{"rooms": [{"nativeRun": {"status": "done"}}]}')
        damaged = self.data / "projects/b/native-rooms.json"
        damaged.parent.mkdir()
        damaged.write_text("damaged")
        self.launch(self.engine, self.data)
        self.service = Service(self)

    def launch(self, *folders):
        engine, data = map(str, folders)
        host.PLIST.write_text(f"""<?xml version="1.0" encoding="UTF-8"?>
<!-- Kept as it is written, with this comment. -->
<plist version="1.0"><dict><key>Label</key><string>{host.LABEL}</string>
<key>EnvironmentVariables</key><dict><key>PATH</key><string>/usr/bin</string></dict>
<key>ProgramArguments</key><array><string>{engine}</string><string>host</string><string>{data}</string></array>
</dict></plist>""")

    def update(self):
        with contextlib.redirect_stdout(io.StringIO()) as out:
            host.update()
        return out.getvalue()

    def backups(self):
        folder = host.ROOT / "release-backups"
        return sorted(item.name for item in folder.iterdir()) if folder.exists() else []

    def test_only_the_engine_changes(self):
        settings, inode = host.PLIST.read_bytes(), self.data.stat().st_ino
        self.assertEqual(host.service_port(), 4321)
        self.update()
        self.assertEqual(host.PLIST.read_bytes(), settings)
        self.assertEqual(self.data.stat().st_ino, inode)
        self.assertEqual(host.digest(self.engine), host.digest(host.BIN / "quorum-native"))
        self.assertTrue(os.access(self.engine, os.X_OK))
        # Neither the launcher nor its channel gets into this installation.
        for item in (host.APP, host.CHANNEL, host.ROOT / "releases"):
            self.assertFalse(item.exists())
        [backup] = self.backups()
        backup = host.ROOT / "release-backups" / backup
        self.assertEqual((backup / "quorum-native").read_bytes(), b"earlier engine")
        self.assertEqual((backup / "data/projects/b/native-rooms.json").read_text(), "damaged")
        self.assertIn("up to date", self.update())
        self.assertEqual(len(self.backups()), 1)
        self.assertEqual(self.service.starts, 2)

    def test_the_signed_build_is_what_runs(self):
        build = host.BIN / "quorum-native"
        plain = host.digest(build)

        def sign(exe):
            subprocess.run(["/usr/bin/codesign", "--force", "-s", "-", "-i", "studio.quorum.test.signed",
                            str(exe)], check=True, stderr=subprocess.DEVNULL)

        with patch.object(host, "sign", sign):
            self.update()
        self.assertNotEqual(host.digest(self.engine), plain)
        self.assertEqual(host.digest(self.engine), host.digest(build))
        self.assertEqual(self.service.loaded, host.digest(build))

    def test_nothing_stops_when_the_build_cannot_be_signed(self):
        with patch.object(host, "sign", side_effect=RuntimeError("refused")), \
                self.assertRaisesRegex(RuntimeError, "refused"):
            self.update()
        self.assertEqual((self.service.starts, self.backups()), (1, []))
        self.assertEqual(self.engine.read_bytes(), b"earlier engine")

    def test_an_engine_that_does_not_start_is_taken_back(self):
        self.service.broken = host.digest(host.BIN / "quorum-native")
        with self.assertRaisesRegex(RuntimeError, "Previous launch configuration restored"):
            self.update()
        self.assertEqual(self.engine.read_bytes(), b"earlier engine")
        self.assertEqual(self.service.loaded, host.digest(self.engine))
        self.assertEqual(host.version()["runningRooms"], 0)

    def test_a_link_to_the_engine_stays_a_link(self):
        link = self.tools / "link/quorum-native"
        link.parent.mkdir()
        link.symlink_to(self.engine)
        self.launch(link, self.data)
        settings = self.tools / "settings.plist"
        host.PLIST.rename(settings)
        host.PLIST.symlink_to(settings)
        self.engine.chmod(0o755)
        self.update()
        self.assertTrue(link.is_symlink() and host.PLIST.is_symlink())
        self.assertEqual(self.engine.stat().st_mode & 0o777, 0o755)
        self.assertEqual(host.digest(self.engine), host.digest(host.BIN / "quorum-native"))

    def test_nothing_stops_when_the_engine_cannot_be_replaced(self):
        self.tools.chmod(0o500)
        self.addCleanup(self.tools.chmod, 0o700)
        with self.assertRaisesRegex(RuntimeError, "Cannot replace"):
            self.update()
        self.assertEqual((self.service.starts, self.backups()), (1, []))

    def built_helper(self):
        """The real engine hands out the helper that it accepts."""
        made = subprocess.run([str(host.BIN / "quorum-native"), "computer-helper"],
                              capture_output=True)
        if made.stderr == b"COMPUTER_UNAVAILABLE\n":
            self.skipTest("this build has no Mac helper")
        self.assertEqual((made.returncode, made.stdout[:4]), (0, b"\xcf\xfa\xed\xfe"))
        return made.stdout

    def helper(self, content, mode=0o700, folder=None):
        path = (folder or self.tools) / "quorum-computer"
        path.write_bytes(content)
        path.chmod(mode)
        return path

    def saved(self):
        [backup] = self.backups()
        return host.ROOT / "release-backups" / backup

    def test_a_helper_that_fits_is_not_touched(self):
        helper = self.helper(self.built_helper())
        before = helper.stat()
        out = self.update()
        self.assertEqual(host.digest(self.engine), host.digest(host.BIN / "quorum-native"))
        # Its permissions belong to this file, so not even a copy takes its place.
        after = helper.stat()
        self.assertEqual((after.st_ino, after.st_mode, after.st_mtime_ns),
                         (before.st_ino, before.st_mode, before.st_mtime_ns))
        self.assertNotIn("permission", out)
        self.assertFalse((self.saved() / "quorum-computer").exists())
        self.assertIn("up to date", self.update())

    def test_another_helper_is_replaced_with_the_engine(self):
        built = self.built_helper()
        helper = self.helper(b"earlier helper", 0o775)
        inode = helper.stat().st_ino
        out = self.update()
        self.assertEqual(host.digest(self.engine), host.digest(host.BIN / "quorum-native"))
        self.assertEqual(helper.read_bytes(), built)
        self.assertNotEqual(helper.stat().st_ino, inode)
        # The engine refuses a helper that others can change.
        self.assertEqual(helper.stat().st_mode & 0o777, 0o755)
        self.assertIn("screen recording and accessibility permission", out)
        self.assertEqual((self.saved() / "quorum-computer").read_bytes(), b"earlier helper")
        self.assertTrue(host.ours(self.saved()))
        self.assertIn("up to date", self.update())
        self.assertEqual(self.service.starts, 2)

    def test_no_helper_is_added_where_there_is_none(self):
        out = self.update()
        self.assertEqual(host.digest(self.engine), host.digest(host.BIN / "quorum-native"))
        self.assertFalse((self.tools / "quorum-computer").exists())
        self.assertFalse((self.saved() / "quorum-computer").exists())
        self.assertEqual(self.service.asked, 0)
        self.assertNotIn("helper", out)

    def test_the_helper_goes_back_with_the_engine(self):
        self.built_helper()
        helper = self.helper(b"earlier helper", 0o750)
        self.service.broken = host.digest(host.BIN / "quorum-native")
        with self.assertRaisesRegex(RuntimeError, "Previous launch configuration restored"):
            self.update()
        self.assertEqual(self.engine.read_bytes(), b"earlier engine")
        self.assertEqual(helper.read_bytes(), b"earlier helper")
        self.assertEqual(helper.stat().st_mode & 0o777, 0o750)
        self.assertEqual(self.service.loaded, host.digest(self.engine))

    def test_the_engine_goes_back_when_the_helper_cannot_be_replaced(self):
        self.built_helper()
        helper = self.helper(b"earlier helper")
        with patch.object(host, "place_helper", side_effect=OSError("disk full")):
            with self.assertRaisesRegex(OSError, "disk full"):
                self.update()
        self.assertEqual(self.engine.read_bytes(), b"earlier engine")
        self.assertEqual(helper.read_bytes(), b"earlier helper")
        self.assertEqual(self.service.loaded, host.digest(self.engine))

    def test_an_engine_without_an_earlier_one_keeps_its_helper(self):
        built = self.built_helper()
        self.launch(host.BIN / "quorum-native", self.data)
        helper = self.helper(b"earlier helper", folder=host.BIN)
        self.service.broken = host.digest(host.BIN / "quorum-native")
        with patch.object(host, "idle", return_value={"startedAt": 1, "runtimeVersion": "1"}):
            with self.assertRaisesRegex(RuntimeError, "Previous launch configuration restored"):
                self.update()
        self.assertEqual(helper.read_bytes(), built)
        self.assertEqual((self.saved() / "quorum-computer").read_bytes(), b"earlier helper")

    def test_a_helper_that_an_earlier_update_left_behind_is_replaced(self):
        built = self.built_helper()
        self.update()
        helper = self.helper(b"earlier helper")
        self.assertNotIn("up to date", self.update())
        self.assertEqual(helper.read_bytes(), built)
        self.assertIn("up to date", self.update())

    def test_the_helper_belongs_beside_the_path_that_is_started(self):
        built = self.built_helper()
        link = self.tools / "link/quorum-native"
        link.parent.mkdir()
        link.symlink_to(self.engine)
        self.launch(link, self.data)
        unused = self.helper(b"nobody starts this one")
        # The engine refuses a link to a helper, even to the right one.
        target = self.tools / "right helper"
        target.write_bytes(built)
        helper = link.with_name("quorum-computer")
        helper.symlink_to("../right helper")
        self.service.broken = host.digest(host.BIN / "quorum-native")
        with self.assertRaisesRegex(RuntimeError, "Previous launch configuration restored"):
            self.update()
        self.assertEqual(os.readlink(helper), "../right helper")
        self.service.broken = None
        self.update()
        self.assertFalse(helper.is_symlink())
        self.assertEqual(helper.read_bytes(), built)
        self.assertEqual(unused.read_bytes(), b"nobody starts this one")

    def test_nothing_stops_when_the_helper_of_the_build_is_unknown(self):
        helper = self.helper(b"earlier helper")
        self.service.refusal = b"quorum-native run DATA_DIR PROJECT\n"
        with self.assertRaisesRegex(RuntimeError, "Build quorum-native"):
            self.update()
        self.assertEqual((self.service.starts, self.backups()), (1, []))
        self.assertEqual(self.engine.read_bytes(), b"earlier engine")
        # A build without Swift is allowed. It has no use for a companion.
        self.service.refusal = b"COMPUTER_UNAVAILABLE\n"
        self.assertIn("has no Mac helper", self.update())
        self.assertEqual(helper.read_bytes(), b"earlier helper")
        self.assertEqual(host.digest(self.engine), host.digest(host.BIN / "quorum-native"))

    def test_other_launch_arguments_are_refused(self):
        self.launch("quorum-native", self.data)
        with self.assertRaisesRegex(RuntimeError, "launch arguments"):
            self.update()
        self.launch(self.tools / "node", self.data)
        with self.assertRaisesRegex(RuntimeError, "launch arguments"):
            self.update()

    def test_only_the_two_newest_backups_of_the_installer_stay(self):
        folder = host.ROOT / "release-backups"
        folder.mkdir(mode=0o700)

        def add(name, *items):
            data = folder / name / "data"
            (data / "cache").mkdir(parents=True)
            (data / "cache/file").write_text("copied")
            (data / "cache").chmod(0o500)
            for item in ("previous.plist", *items):
                (folder / name / item).write_text(name)
            return name

        # Somebody went back to the oldest one by starting from it.
        in_use = add("20260101-host-in_use_0")
        old = [add(f"2026010{day}-host-abcdef_{day}") for day in range(2, 6)]
        others = [in_use, add("20260106-host-abcdef_6", "my notes"), add("my own backup")]
        (folder / "20260107-host-abcdef_7").symlink_to(self.data)
        others.append("20260107-host-abcdef_7")
        self.addCleanup(lambda: [item.chmod(0o700) for item in folder.glob("*/data/cache")])
        for item in ("host.json", "host.pid"):
            shutil.copy2(self.data / item, folder / in_use / "data" / item)
        self.launch(self.engine, folder / in_use / "data")

        self.assertEqual(self.update().count("Removed backup"), 3)
        left = set(self.backups())
        self.assertTrue(left > {*others, old[-1]})
        [made] = left - {*others, old[-1]}
        self.assertTrue(host.ours(folder / made))


if __name__ == "__main__":
    os.umask(0o077)
    unittest.main()
