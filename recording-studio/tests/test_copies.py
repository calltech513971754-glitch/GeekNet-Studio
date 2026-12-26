"""Copies of the projects on another computer: that they are whole, that they come back, and what happens when something
goes wrong on the way. The other computer is a folder of this one and, where Samba is installed, a file server like the
one in a QNAP."""

import atexit
import getpass
import json
import os
import shutil
import signal
import socket
import subprocess
import tempfile
import threading
import time
import unittest
from pathlib import Path
from urllib.parse import quote

from client import Refused
from computer import WINDOWS
from test_whole import PASSWORD, RATE, Studio, codes, left_side, sound

SECRET = "סוד geheim 1%\"'"
# A QNAP can keep what is removed over the network in a folder of its own. Samba does it with this.
BIN = "vfs objects = recycle\nrecycle:repository = @Recycle\nrecycle:keeptree = yes\n" if any(Path("/usr/lib").glob("*/samba/vfs/recycle.so")) else ""


class Files:
    """A file server with a shared folder of its own. It runs as whoever runs the tests, and only this computer reaches it."""

    @staticmethod
    def here():
        return all(map(shutil.which, ("smbd", "smbclient", "pdbedit")))

    def __init__(self, port, more=""):
        self.folder, self.port, self.user = Path(tempfile.mkdtemp(prefix="geeknet-files-")), port, getpass.getuser()
        self.shared, self.locked = self.folder / "shared", self.folder / "locked"
        for name in ("shared", "locked", "private", "lock", "state", "cache", "pid", "ncalrpc"):
            (self.folder / name).mkdir()
        self.settings(more)
        subprocess.run(["pdbedit", "-s", self.folder / "smb.conf", "-a", "-t", "-u", self.user], input=f"{SECRET}\n{SECRET}\n", capture_output=True, text=True, check=True)
        self.start()

    def settings(self, more=""):
        folders = "\n".join(f"{name} = {self.folder / place}" for name, place in (("private dir", "private"), ("lock directory", "lock"), ("state directory", "state"), ("cache directory", "cache"), ("pid directory", "pid"), ("ncalrpc dir", "ncalrpc"), ("log file", "log"), ("passdb backend", "private/passdb.tdb")))
        (self.folder / "smb.conf").write_text(f"""[global]
server role = standalone server
smb ports = {self.port}
interfaces = 127.0.0.1
bind interfaces only = yes
map to guest = never
load printers = no
disable spoolss = yes
{folders.replace("passdb backend = ", "passdb backend = tdbsam:")}
{more}
[Backup]
path = {self.shared}
read only = no
{BIN}[Locked]
path = {self.locked}
""")

    def start(self):
        self.process = subprocess.Popen(["smbd", "-F", "--no-process-group", "-s", self.folder / "smb.conf"], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
        atexit.register(lambda process=self.process: process.poll() is None and process.kill())     # when somebody stops the tests
        end = time.monotonic() + 20
        while True:
            try:
                return socket.create_connection(("127.0.0.1", self.port), 1).close()
            except OSError:
                assert time.monotonic() < end and self.process.poll() is None, "the file server did not start: " + (self.folder / "log").read_text(errors="replace")[-2000:]
                time.sleep(0.05)

    def hold(self, file):
        """Another program that has a file of the shared folder open, and stands still in the middle of it."""
        folders = "".join(f"{name} = {self.folder / 'private'}\n" for name in ("private dir", "lock directory", "state directory", "cache directory", "pid directory"))
        (self.folder / "reader.conf").write_text(f"[global]\n{folders}")
        (self.folder / "auth").write_text(f"username = {self.user}\npassword = {SECRET}\n")
        folder, name = str(file.parent.relative_to(self.shared)).replace("/", "\\"), file.name
        reader = subprocess.Popen(["smbclient", "//127.0.0.1/Backup", "-p", str(self.port), "-s", self.folder / "reader.conf", "-A", self.folder / "auth", f"--directory={folder}", "-c", f'get "{name}" -'], env={**os.environ, "LC_ALL": "C.UTF-8"}, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        assert reader.stdout.read(1), "it could not be opened"
        return reader

    def stop(self):
        os.killpg(self.process.pid, signal.SIGKILL)
        self.process.wait()

    def end(self):
        self.stop()
        shutil.rmtree(self.folder)


class Gate:
    """A cable to the file server that can be slow, and that can be cut."""

    def __init__(self, port, to):
        self.to, self.pace, self.cut_after, self.passed = to, None, None, 0
        self.door = socket.create_server(("127.0.0.1", port))
        threading.Thread(target=self.open, daemon=True).start()

    def open(self):
        while True:
            try:
                near = self.door.accept()[0]
            except OSError:
                return
            far = socket.create_connection(("127.0.0.1", self.to))
            for one, other in ((near, far), (far, near)):
                threading.Thread(target=self.carry, args=(one, other), daemon=True).start()

    def carry(self, one, other):
        try:
            while data := one.recv(1 << 16):
                self.passed += len(data)
                if self.cut_after is not None and self.passed > self.cut_after:
                    break
                if self.pace:
                    time.sleep(len(data) / self.pace)
                other.sendall(data)
        except OSError:
            pass
        for end in (one, other):
            try:
                end.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass
        one.close()     # the other direction closes the other one

    def end(self):
        self.door.close()


class Copies(unittest.TestCase):
    """What is the same wherever the copies go."""

    PORT = 18530

    @classmethod
    def setUpClass(cls):
        if cls is Copies:
            raise unittest.SkipTest("only for the others")
        cls.studio = Studio(cls.PORT, GEEKNET_QUIET="1")
        cls.addClassCleanup(cls.studio.end)
        cls.client = cls.studio.administrator()

    def tearDown(self):
        self.client.until(lambda state: not state["recording"], 15, "the end of the recording")
        self.client.post("copies", {"do": "off"})
        for project in self.client.get("projects")["projects"]:
            self.client.do("discard", id=project["id"])

    def look(self, client=None):
        return (client or self.client).get("copies")

    def until(self, check, what, seconds=30):
        end = time.monotonic() + seconds
        while not (found := check(self.look())):
            assert time.monotonic() < end, f"not within {seconds} seconds: {what}; {json.dumps(self.look(), ensure_ascii=False)}"
            time.sleep(0.05)
        return found

    def done(self, what="the copies"):
        """Waits until every project that can be copied is there."""
        return self.until(lambda found: found["checked"] and not found["at_work"] and not found["asked"] and not found["fault"] and not any(project["waits"] for project in found["projects"]) and found, what)

    def refused(self, code, ask):
        with self.assertRaises(Refused) as refused:
            ask()
        self.assertEqual(refused.exception.code, code)

    def save(self, place, password=PASSWORD, keep=2, **more):
        return self.client.post("copies", {"do": "save", "place": place, "password": password, "keep": keep, **more})

    def song(self, name, seconds=3):
        id = self.client.do("create", name=name, client="אמל", rate=RATE, tempo=100, beats=4)["id"]
        self.client.upload("import", sound(seconds, [RATE], tone=0.3), name="מוזיקה.wav")
        return id

    def mix(self):
        self.client.do("export", stems=False, format="wav", peak=None)
        done = self.client.until(lambda state: state["exports"] and state["exports"][-1]["state"] != "working" and state["exports"][-1], 60, "the export")
        return left_side(self.client.ask("GET", f"/api/exports/{quote(done['files'][0])}"))


class Folder(Copies):
    """On a Mac and on Windows the disk of the other computer is a folder like any other."""

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls.disk = cls.studio.folder / "disk"
        if cls is Network:
            cls.disk = over_the_network(cls.disk)

    def setUp(self):
        self.disk.mkdir()
        self.addCleanup(shutil.rmtree, self.disk)
        self.there, self.place = self.disk / "Copies", {"kind": "folder", "path": str(self.disk / "Copies")}

    def files(self):
        return sorted(path.name for path in self.there.iterdir())

    def test_a_project_is_copied_by_itself_and_comes_back(self):
        id = self.song("שיר: \"לגיבוי\" (א)")
        self.client.do("add_track", name="קול")
        voice = self.client.project()["tracks"][1]["id"]
        self.client.do("track", track=voice, name="קול", inputs=[0], armed=True, monitor=False)
        self.client.record(0, 0.5)
        self.client.do("strip", track=voice, strip={**self.client.project()["tracks"][1]["strip"], "press": 0.5, "room": 0.3})
        before, heard = self.client.project(), self.mix()
        self.assertFalse(self.client.whole()["copies"]["on"])

        self.refused("share_missing", lambda: self.save({"kind": "folder", "path": str(self.disk / "nothing" / "Copies")}))
        self.refused("share_path_windows" if WINDOWS else "share_path", lambda: self.save({"kind": "folder", "path": "Copies"}))
        self.refused("short_pack_password", lambda: self.save(self.place, "too short"))
        self.refused("bad_request", lambda: self.save(self.place, keep=0))
        self.assertFalse(self.client.whole()["copies"]["on"])
        self.save(self.place)
        found = self.done()
        [first] = self.files()
        self.assertRegex(first, rf"^שיר לגיבוי \(א\) \d{{4}}-\d\d-\d\d \d\d\.\d\d\.\d\d {id}\.zip$")
        data = (self.there / first).read_bytes()
        self.assertFalse(any(word.encode() in data for word in ("לגיבוי", "tracks", "אמל")), "something can be read without the password")
        [project] = found["projects"]
        self.assertEqual((project["id"], project["size"], project["waits"], project["damaged"]), (id, len(data), False, False))
        self.assertAlmostEqual(project["copied"], time.time(), delta=30)

        # Whatever changes is copied again, and only so many are kept. What else lies there is left alone.
        (self.there / "חופשה 2020.zip").write_bytes(b"family")
        for tempo in (101, 102, 100):
            self.client.do("tempo", tempo=tempo, beats=4)
            self.until(lambda found, old=self.files(): self.files() != old and not found["at_work"] and not found["projects"][0]["waits"], "the next copy")
        self.assertEqual(len(self.files()), 3)
        self.assertNotIn(first, self.files())
        self.assertEqual((self.there / "חופשה 2020.zip").read_bytes(), b"family")

        self.client.do("discard", id=id)
        rows = self.client.post("copies", {"do": "there"})["copies"]
        self.assertEqual([(row["song"], row["project"], row["file"] in self.files()) for row in rows], [("שיר לגיבוי (א)", id, True)] * 2)
        self.assertGreater((rows[0]["day"], rows[0]["time"]), (rows[1]["day"], rows[1]["time"]))
        back = self.client.post("copies", {"do": "restore", "file": rows[0]["file"]})
        self.assertEqual(back["name"], "שיר: \"לגיבוי\" (א)")
        self.client.do("open", id=back["id"])
        self.assertEqual(self.client.project(), before)
        self.assertTrue(self.mix() == heard, "the mix is not the same, sample by sample")
        self.assertEqual(list((self.studio.data / "incoming").iterdir()), [])
        for wrong in ("חופשה 2020.zip", "../../data/users.json", "", "a 2026-12-24 22.30.05 0123456789ab.zip"):
            self.refused("not_found", lambda wrong=wrong: self.client.post("copies", {"do": "restore", "file": wrong}))

    def test_another_password(self):
        id = self.song("סיסמה")
        self.save(self.place)
        self.done()
        [old] = self.files()
        # What nobody changes is copied again as well: whoever only knows the new password can open everything.
        self.save(self.place, "another password")
        self.until(lambda found: len(self.files()) == 2 and not found["at_work"], "a copy with the new password")
        self.client.do("discard", id=id)
        answer = self.client.post("copies", {"do": "restore", "file": old})
        self.assertEqual(list(answer), ["file"])
        self.refused("bad_pack_password", lambda: self.client.post("pack", {"do": "open", "file": answer["file"], "password": "another password"}))
        self.assertEqual(self.client.post("pack", {"do": "open", "file": answer["file"], "password": PASSWORD})["name"], "סיסמה")
        new = next(name for name in self.files() if name != old)
        self.assertEqual(self.client.post("copies", {"do": "restore", "file": new})["name"], "סיסמה (2)")

    def test_who_may_do_what(self):
        self.song("הרשאות")
        self.save(self.place)
        self.done()
        engineer, musician = self.studio.person("engineer"), self.studio.person("musician")
        self.assertEqual(self.look()["plan"], {"on": True, "place": self.place, "keep": 2, "password": PASSWORD})
        self.assertEqual(self.look(engineer)["plan"], {"on": True, "place": self.place, "keep": 2})
        self.assertNotIn(PASSWORD, json.dumps(self.client.state()))
        for what in ({"do": "save", "place": self.place, "password": PASSWORD, "keep": 2}, {"do": "off"}):
            self.refused("not_allowed", lambda what=what: engineer.post("copies", what))
        self.refused("not_allowed", lambda: self.look(musician))
        for what in ("now", "there"):
            self.refused("not_allowed", lambda what=what: musician.post("copies", {"do": what}))
        engineer.post("copies", {"do": "now"})
        file = engineer.post("copies", {"do": "there"})["copies"][0]["file"]
        self.assertEqual(engineer.post("copies", {"do": "restore", "file": file})["name"], "הרשאות (2)")
        self.client.post("copies", {"do": "off"})
        self.assertFalse(self.client.whole()["copies"]["on"])
        for what in ("now", "there"):
            self.refused("not_found", lambda what=what: self.client.post("copies", {"do": what}))
        self.assertEqual([row["what"] for row in self.client.get("activity")["activity"] if row["what"].startswith("cop")][:3], ["copies_off", "copy_restored", "copies_on"])
        if os.name == "posix":
            self.assertEqual([path.stat().st_mode & 0o777 for path in (self.studio.data / "backup", self.studio.data / "backup" / "settings.json")], [0o700, 0o600])

    def test_a_fault_is_told_and_passes(self):
        self.song("ראשון")
        broken = self.song("שני")
        self.save(self.place)
        self.done()
        shutil.rmtree(self.there)
        self.there.write_text("somebody put a file there")
        self.client.post("copies", {"do": "now"})
        self.until(lambda found: (found["fault"] or {}).get("code") == "share_missing", "the fault")
        self.assertEqual(self.client.whole()["copies"]["fault"], {"code": "share_missing", "song": None})
        self.assertEqual(codes(self.client)[-1], "copy_failed")
        self.there.unlink()
        # One project that cannot be copied keeps no other from it.
        self.song("שלישי")
        half = self.studio.data / "projects" / broken / "recording.json"
        half.write_text("{}")
        self.save(self.place)
        found = self.until(lambda found: found["fault"] and not found["at_work"] and len(self.files()) == 2 and found, "the fault of one project, and the copies of the others")
        self.assertEqual(found["fault"], {"code": "unfinished", "song": "שני"})
        self.assertEqual([project["waits"] for project in found["projects"] if project["id"] == broken], [True])
        half.unlink()
        self.client.post("copies", {"do": "now"})
        self.done()
        self.assertEqual(len(self.files()), 3)

    def test_what_the_disk_lost_is_kept_there(self):
        id = self.song("דיסק תקול")
        self.save(self.place, keep=1)
        self.done()
        [whole] = self.files()
        next((self.studio.data / "projects" / id / "audio").glob("*.wav")).unlink()
        seen = {whole}
        for tempo in (90, 91):
            self.client.do("tempo", tempo=tempo, beats=4)
            seen |= self.until(lambda found: not found["at_work"] and {file for file in self.files() if file.endswith(".zip")} - seen, "the next copy")
        # The only one with the recording stays, and those without it do not fill the room there.
        [lacks] = set(self.files()) - {whole}
        self.assertEqual((len(seen), len(self.files())), (3, 2))
        self.assertEqual({row["file"]: row["lacks"] for row in self.client.post("copies", {"do": "there"})["copies"]}, {whole: False, lacks: True})
        self.assertEqual((self.look()["projects"][0]["lost"], self.client.whole()["copies"]["lost"]), (1, True))
        self.assertEqual(self.client.post("pack", {"do": "make", "project": id, "password": PASSWORD})["lost"], 1)
        self.client.do("discard", id=id)
        self.assertFalse(self.client.whole()["copies"]["lost"])     # what is gone here worries nobody

    def test_after_a_restart_it_goes_on(self):
        self.song("אחרי הפעלה")
        self.save(self.place)
        self.done()
        self.studio.stop()
        self.studio.output.close()
        [file] = (self.studio.data / "projects").glob("*/project.json")
        file.write_text(file.read_text().replace("אמל", "דנה"))
        self.studio.start()
        type(self).client = self.studio.client = self.client.sign_in("admin", PASSWORD)
        self.until(lambda found: len(self.files()) == 2 and not found["at_work"], "a copy without anybody asking")
        self.assertEqual(self.look()["plan"]["place"], self.place)


def over_the_network(path):
    """The way to a folder of this computer that goes through its network. An administrator of Windows has one to each disk."""
    return Path(rf"\\localhost\{path.drive[0]}$", *path.parts[1:])


@unittest.skipUnless(WINDOWS and os.path.exists(over_the_network(Path(tempfile.gettempdir()).resolve())), "only an administrator of Windows has a way through the network")
class Network(Folder):
    """The same as with a QNAP on Windows: it speaks SMB, and the studio sees a folder."""

    PORT = 18531


@unittest.skipUnless(Files.here(), "Samba is not installed")
class Share(Copies):
    """A shared folder of another computer, as on a QNAP."""

    PORT = 18532

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls.server = Files(18533)
        cls.addClassCleanup(lambda: cls.server.end())
        cls.gate = Gate(18534, 18533)
        cls.addClassCleanup(cls.gate.end)

    def setUp(self):
        self.gate.pace = self.gate.cut_after = None
        self.there = self.server.shared / "GeekNet" / "אולפן א"

    def tearDown(self):
        self.gate.pace = self.gate.cut_after = None
        super().tearDown()
        shutil.rmtree(self.server.shared / "GeekNet", ignore_errors=True)

    def place(self, **more):
        return {"kind": "share", "host": "127.0.0.1:18534", "share": "Backup", "folder": "GeekNet/אולפן א", "user": self.server.user, **more}

    def files(self):
        return sorted(path.name for path in self.there.iterdir())

    def test_it_says_what_is_wrong(self):
        for code, more, secret in (
            ("share_address", {"host": "127.0.0.1:9"}, SECRET), ("share_address", {"host": "nas;reboot"}, SECRET), ("share_name", {"share": "Nothing"}, SECRET), ("share_name", {"share": "a\";!id"}, SECRET),
            ("share_rights", {"share": "Locked"}, SECRET), ("share_folder", {"folder": "a/../b"}, SECRET), ("share_sign_in", {}, "wrong"), ("share_sign_in", {"user": "nobody else"}, SECRET), ("share_sign_in", {}, None),
        ):
            with self.subTest(code=code, **more):
                self.refused(code, lambda more=more, secret=secret: self.save(self.place(**more), secret=secret))
        self.assertFalse(self.client.whole()["copies"]["on"])
        self.assertFalse((self.studio.data / "backup" / "try").exists())

    def test_a_project_goes_there_and_comes_back(self):
        id = self.song("שיר ל-QNAP")
        before, heard = self.client.project(), self.mix()
        self.assertGreater(self.save(self.place(), secret=SECRET)["free"], 0)
        self.done()
        [file] = self.files()
        self.assertTrue(file.startswith("שיר ל-QNAP ") and file.endswith(f" {id}.zip"), file)
        self.client.do("discard", id=id)
        [row] = self.client.post("copies", {"do": "there"})["copies"]
        self.assertEqual((row["file"], row["song"], row["size"]), (file, "שיר ל-QNAP", (self.there / file).stat().st_size))
        self.client.do("open", id=self.client.post("copies", {"do": "restore", "file": file})["id"])
        self.assertEqual(self.client.project(), before)
        self.assertTrue(self.mix() == heard, "the mix is not the same, sample by sample")

        # How to sign in there is told to nobody, and it goes to no other computer and for no other person.
        self.assertFalse(any(word in json.dumps([self.look(), self.client.state()], ensure_ascii=False) for word in (SECRET, "geheim")))
        self.save(self.place(folder="GeekNet"))
        for more in ({"host": "127.0.0.1:18533"}, {"user": "another"}):
            self.refused("share_sign_in", lambda more=more: self.save(self.place(**more)))
        self.client.post("copies", {"do": "off"})
        self.assertFalse((self.studio.data / "backup" / "auth").exists())
        self.refused("share_sign_in", lambda: self.save(self.place()))

    def test_a_cable_that_is_pulled_out(self):
        id = self.song("כבל", 60)
        self.save(self.place(), secret=SECRET)
        self.done()
        for part in (0.4, 1.5):         # while it is sent, and while it is read back
            size = self.look()["projects"][0]["size"]
            self.client.do("tempo", tempo=100 + part, beats=4)
            self.gate.passed, self.gate.cut_after = 0, size * part
            self.until(lambda found: (found["fault"] or {}).get("code") == "share_address", "the fault")
            self.assertEqual(len([file for file in self.files() if file.endswith(".zip")]), 1)
            self.gate.cut_after = None
            self.client.post("copies", {"do": "now"})
            self.done()
            self.assertEqual([file.endswith(".zip") for file in self.files()], [True, True])
            next(path for path in self.there.iterdir()).unlink()
        self.assertEqual(self.look()["projects"][0]["id"], id)

    def test_a_recording_goes_first(self):
        self.song("קודם מקליטים", 60)
        self.client.do("add_track", name="קול")
        voice = self.client.project()["tracks"][1]["id"]
        self.client.do("track", track=voice, name="קול", inputs=[0], armed=True, monitor=False)
        self.save(self.place(), secret=SECRET)
        self.done()
        self.client.do("tempo", tempo=90, beats=4)
        self.gate.pace = 3_000_000
        self.until(lambda found: found["at_work"] and found["at_work"]["does"] == "send" and found["at_work"]["part"] > 0.1, "the sending")
        self.client.do("record", **{"from": 0})
        self.until(lambda found: not found["at_work"], "the end of the sending", 10)
        self.refused("recording", lambda: self.client.post("copies", {"do": "now"}))
        time.sleep(1.5)
        self.assertIsNone(self.look()["at_work"])
        self.gate.pace = None
        self.client.do("stop")
        self.client.until(lambda state: not state["recording"], 15, "the end of the recording")
        found = self.until(lambda found: not found["at_work"] and not found["projects"][0]["waits"] and found, "the copy afterwards")
        self.assertIsNone(found["fault"])
        self.assertEqual([file.endswith(".zip") for file in self.files()], [True, True])

    def test_a_file_that_somebody_has_open_there(self):
        self.song("פתוח", 30)
        self.save(self.place(), keep=1, secret=SECRET)
        self.done()
        # The older copy cannot go now, and goes after the next one.
        [first] = self.files()
        with self.server.hold(self.there / first) as reader:
            self.client.do("tempo", tempo=90, beats=4)
            self.until(lambda found: found["projects"][0]["waits"], "the change")
            self.done("the copy, although an older one is open there")
            self.assertEqual([len(self.files()), first in self.files()], [2, True])
            reader.kill()
        # A scanner looks at every new file. The copy gets its name when that lets go.
        self.client.do("tempo", tempo=91, beats=4)
        part = lambda: next((path for path in self.there.glob("*.part") if path.stat().st_size), None)
        self.gate.pace = 1_500_000
        with self.server.hold(self.until(lambda found: part(), "the file there")) as reader:
            self.gate.pace = None
            self.until(lambda found: found["at_work"] and found["at_work"]["does"] == "check" and found["at_work"]["part"] >= 1, "the end of the reading")
            time.sleep(1.5)
            self.assertTrue(self.look()["at_work"] and part())
            reader.kill()
        self.done("the copy, when nobody has it open any more")
        [last] = self.files()
        self.assertTrue(last.endswith(".zip") and last != first)

    def test_no_room_there(self):
        self.song("אין מקום")
        self.save(self.place(), secret=SECRET)
        self.done()
        for more, code in (("max disk size = 50", "share_full"), ("", None)):
            self.server.stop()
            self.server.settings(more)
            self.server.start()
            self.client.do("tempo", tempo=90 if more else 91, beats=4)
            self.client.post("copies", {"do": "now"})
            self.until(lambda found, code=code: not found["asked"] and not found["at_work"] and found["checked"] and (found["fault"] or {}).get("code") == code and (code or not found["projects"][0]["waits"]), code or "room again")

    @unittest.skipUnless(BIN, "Samba came without its recycle bin")
    def test_what_is_removed_there_takes_no_room(self):
        id = self.song("סל המחזור")
        self.save(self.place(), secret=SECRET, keep=1)
        self.done()
        [first] = self.files()
        self.client.do("tempo", tempo=91, beats=4)
        self.until(lambda found: not found["at_work"] and self.files() != [first] and len(self.files()) == 1, "the second copy")
        kept = {path.name: path.stat().st_size for path in (self.server.shared / "@Recycle").rglob("*.zip*") if id in path.name}
        self.assertEqual(kept, {f"{first}.part": 0})

    def test_a_server_from_long_ago(self):
        old = Files(18535, "server min protocol = NT1\nserver max protocol = NT1")
        self.addCleanup(old.end)
        self.refused("share_old", lambda: self.save(self.place(host="127.0.0.1:18535"), secret=SECRET))


if __name__ == "__main__":
    unittest.main()
