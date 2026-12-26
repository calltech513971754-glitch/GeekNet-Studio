from pathlib import Path

VERSION = "0.15.3"     # the interface lists what each version brought, in web/words.js
TRIAL = (Path(__file__).resolve().parent.parent / "system" / "trial").is_file()     # from a disc that was made to be tried: iso/build.sh
