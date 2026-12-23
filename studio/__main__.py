"""Command line: run the studio, create a user, choose who can open it."""

import argparse
import getpass
import logging
import os
import secrets
import shutil
import signal
import subprocess
import sys
import threading

from .activity import CONSOLE, Activity
from .engine import Studio
from .media import redactor
from .server import Server
from .store import Path, Refused, Users, read_json, write_private
from .support import LETTERS

DEFAULT_FOLDER = "/var/lib/geeknet-studio"
PORT = 8480
CONSOLE_TEXT = "RUNTIME_DIRECTORY"      # systemd names the folder whose text the login screen shows


def create_user(folder):
    users = Users(folder)
    print("יצירת משתמש לאולפן")
    while True:
        name = input("שם משתמש (אותיות באנגלית ומספרים): ").strip()
        password = getpass.getpass("סיסמה, לפחות 10 תווים (לא תוצג): ")
        if password != getpass.getpass("אותה סיסמה שוב: "):
            print("הסיסמאות שונות. מנסים שוב.")
            continue
        # New users made here are administrators; the rest are added on the Users page.
        # A lost phone: a new password alone must not quietly remove the second step.
        reset = users.exists(name) and input("לאפס גם את האימות הדו-שלבי? (y/n) [n]: ").strip().lower() == "y"
        try:
            known = users.exists(name)
            users.set(name, password, reset)
            Activity(folder).add(CONSOLE, "user-changed" if known else "user-added", name,
                                 [["password", None, None]] + ([["reset", None, None]] if reset else []))
        except Refused as error:
            print({"bad_user": "שם המשתמש צריך 2 עד 32 אותיות באנגלית או מספרים.",
                   "short_password": "הסיסמה קצרה מ-10 תווים.",
                   "too_many": "יש כבר 50 משתמשים."}[error.code])
            continue
        print(f"המשתמש {name} נשמר. האימות הדו-שלבי יוגדר בכניסה הראשונה לאולפן.")
        return


def change_server(folder, **values):
    write_private(folder / "server.json", {**read_json(folder / "server.json", {}), **values})


def set_network(folder, on):
    """Opening the studio to the network also turns on encryption."""
    if on and not (folder / "tls.key").exists():
        subprocess.run(["openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt",
                        "ec_paramgen_curve:prime256v1", "-nodes", "-days", "3650",
                        "-subj", "/CN=geeknet-studio", "-keyout", str(folder / "tls.key"),
                        "-out", str(folder / "tls.crt")],
                       check=True, stderr=subprocess.DEVNULL)
    change_server(folder, network=on)
    print("פתוח לרשת המקומית." if on else "פתוח רק במחשב הזה.")


def become_owner(folder):
    """With sudo, continue as the studio's own user. Writing as root into a folder that the
    service controls would let a hijacked service redirect the write to any file."""
    owner = folder.stat()
    if os.geteuid() == 0 and owner.st_uid != 0:
        os.setgroups([])
        os.setgid(owner.st_gid)
        os.setuid(owner.st_uid)


def show_on_console(network, port, code=None):
    """What the computer's own screen says above the login line. \\4 is filled in by the login screen."""
    if not os.environ.get(CONSOLE_TEXT):
        return
    path = Path(os.environ[CONSOLE_TEXT]) / "console.issue"
    lines = ["", "GeekNet Studio"]
    if network:
        lines.append(f"Open in a browser on this network:  https://\\4:{port}")
        lines.append("Fixed address or another port:      sudo geeknet-network")
    if code:
        lines.append(f"Setup code:  {code[:4]}-{code[4:]}")
    path.write_text("\n".join([*lines, "", ""]), encoding="ascii")
    path.chmod(0o644)


def run(folder, port):
    for tool in ("ffmpeg", "openssl"):
        if not shutil.which(tool):
            sys.exit(f"{tool} is not installed")
    saved = read_json(folder / "server.json", {})
    network, port = saved.get("network", False), port or saved.get("port", PORT)
    studio = Studio(folder)
    server = Server(("0.0.0.0" if network else "127.0.0.1", port), studio, Users(folder),
                    (folder / "tls.crt", folder / "tls.key") if network else None)
    code = None if any(True for _ in server.sessions.users.list()) else "".join(secrets.choice(LETTERS) for _ in range(8))
    server.setup_code = code
    server.setup_done = lambda: show_on_console(network, port)
    show_on_console(network, port, code)
    threading.excepthook = lambda found: logging.getLogger("studio").error(
        "a thread stopped", exc_info=(found.exc_type, found.exc_value, found.exc_traceback))
    studio.start()
    stopping = threading.Event()
    for number in (signal.SIGINT, signal.SIGTERM):
        signal.signal(number, lambda *_: stopping.set())
    threading.Thread(target=server.serve_forever, daemon=True).start()
    logging.getLogger("studio").info("open %s://%s:%d", "https" if network else "http",
                                     "<this computer's address>" if network else "localhost", port)
    stopping.wait()
    studio.close()


def main():
    parser = argparse.ArgumentParser(prog="geeknet-studio")
    parser.add_argument("--data", default=DEFAULT_FOLDER, help="folder for settings and recordings")
    commands = parser.add_subparsers(dest="command", required=True)
    runner = commands.add_parser("run", help="run the studio")
    runner.add_argument("--port", type=int, help="instead of the chosen port, for a trial")
    commands.add_parser("user", help="create a user or change a password")
    remover = commands.add_parser("remove-user", help="remove a user and end their sessions")
    remover.add_argument("name")
    network = commands.add_parser("network", help="allow other computers on the network")
    network.add_argument("state", choices=("on", "off"))
    port = commands.add_parser("port", help="choose the port; it changes when the studio is restarted")
    port.add_argument("number", type=int, choices=range(1024, 65536), metavar="1024-65535")
    options = parser.parse_args()

    handler = logging.StreamHandler()
    handler.addFilter(redactor)
    logging.basicConfig(level=logging.INFO, handlers=[handler],
                        format="%(levelname)s %(message)s" if "INVOCATION_ID" in os.environ
                        else "%(asctime)s %(levelname)s %(message)s")
    folder = Path(options.data)
    os.umask(0o077)         # settings, recordings and keys are nobody else's business
    try:
        folder.mkdir(parents=True, exist_ok=True)
        become_owner(folder)
        if options.command == "user":
            create_user(folder)
        elif options.command == "remove-user":
            try:
                found = Users(folder).remove(options.name)
            except Refused:
                sys.exit("זה המנהל היחיד. קודם יוצרים מנהל אחר.")
            if found:
                Activity(folder).add(CONSOLE, "user-removed", options.name)
            print(f"המשתמש {options.name} נמחק." if found else f"אין משתמש בשם {options.name}.")
        elif options.command == "network":
            set_network(folder, options.state == "on")
        elif options.command == "port":
            change_server(folder, port=options.number)
            print(f"הפורט יהיה {options.number} אחרי הפעלה מחדש של האולפן.")
        else:
            run(folder, options.port)
    except PermissionError as error:
        sys.exit(f"{error}\nמריצים עם sudo")
    except (KeyboardInterrupt, EOFError):
        sys.exit(130)


if __name__ == "__main__":
    main()
