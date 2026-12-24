"""What the page makes of the notes of a voice, in tune.js beside this file. Node runs it, where there is one."""

import shutil
import subprocess
import unittest
from pathlib import Path


class Tune(unittest.TestCase):
    @unittest.skipUnless(shutil.which("node"), "there is no Node on this computer")
    def test_the_page_for_the_notes_of_a_voice(self):
        run = subprocess.run(["node", "--test", str(Path(__file__).with_name("tune.js"))], capture_output=True, text=True, timeout=120)
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)


if __name__ == "__main__":
    unittest.main()
