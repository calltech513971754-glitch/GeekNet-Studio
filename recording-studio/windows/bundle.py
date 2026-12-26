"""Makes the installation file for Windows of the program that was built.

    python -B windows/bundle.py PROGRAM OUTPUT.exe MAKENSIS ...

MAKENSIS is how the tool NSIS is called here."""

import hashlib
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
STRIPE = "180E32"       # beside the text in the installer, the colour that is around the cable in the picture


def with_window(program):
    """The same program for a double click. The two differ only in a number, by which Windows knows whether to open a
    console for it: 3 with one, 2 without. A program without one could not ask for a password in a terminal."""
    program = bytearray(program)
    place = struct.unpack_from("<I", program, 0x3C)[0] + 0x5C
    assert program[:2] == b"MZ" and struct.unpack_from("<H", program, place)[0] == 3
    struct.pack_into("<H", program, place, 2)
    return program


def picture(colour):
    """The smallest one in which everything has this colour."""
    red, green, blue = bytes.fromhex(colour)
    return struct.pack("<2sIIIIiiHHIIiiII", b"BM", 58, 0, 54, 40, 1, 1, 1, 24, 0, 4, 0, 0, 0, 0) + bytes([blue, green, red, 0])


def main():
    program, output, makensis = Path(sys.argv[1]).read_bytes(), Path(sys.argv[2]).resolve(), sys.argv[3:]
    version = next(line.split('"')[1] for line in (HERE.parent / "Cargo.toml").read_text(encoding="utf-8").splitlines() if line.startswith("version"))
    with tempfile.TemporaryDirectory() as folder:
        folder = Path(folder)
        (folder / "geeknet-recording.exe").write_bytes(program)
        (folder / "GeekNet Recording.exe").write_bytes(with_window(program))
        (folder / "stripe.bmp").write_bytes(picture(STRIPE))
        known = {"VERSION": version, "SIZE": 2 * len(program) // 1024, "STRIPE": STRIPE, "FOLDER": folder, "OUTPUT": output}
        # Without a slash at the beginning it understands the same on every system.
        subprocess.run([*makensis, "-V2", "-WX", "-INPUTCHARSET", "UTF8", *(f"-D{name}={value}" for name, value in known.items()), "installer.nsi"], check=True, cwd=HERE)
    total = hashlib.sha256(output.read_bytes()).hexdigest()
    output.with_name(f"{output.name}.sha256").write_text(f"{total}  {output.name}\n", encoding="utf-8", newline="\n")
    print(f"{output.name}: {output.stat().st_size} bytes, {total}")


if __name__ == "__main__":
    main()
