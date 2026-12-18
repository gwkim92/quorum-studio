"""Run after building quorum-host and quorum-native. Never load a real LaunchAgent."""
import importlib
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
class MacUpdate(unittest.TestCase):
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
        locations.start()
        self.addCleanup(locations.stop)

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


if __name__ == "__main__":
    os.umask(0o077)
    unittest.main()
