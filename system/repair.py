"""Finding and fixing faults on this computer with Claude Code, by a person who signs in with an
account of their own.

    geeknet-repair              start Claude Code on the studio's program, as an ordinary user
    sudo geeknet-repair setup   install it, and let computers on this network connect with SSH
    sudo geeknet-repair off     stop SSH, and remove Claude Code

Claude Code comes from Anthropic's own package source, never from the studio's disc or updates, and
only when somebody asks for it. It runs as the person who started it: it can read the studio's log,
but not its settings, camera passwords, stream keys or recordings. In English, like the other
commands of the text screen. Standard library only."""

import os
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.request
from pathlib import Path

KEY_URL = "https://downloads.claude.ai/keys/claude-code.asc"
FINGERPRINT = "31DDDE24DDFAB679F42D7BD2BAA929FF1A7ECACE"       # code.claude.com/docs/en/setup
KEY = Path("/etc/apt/keyrings/claude-code.asc")
SOURCE = Path("/etc/apt/sources.list.d/claude-code.list")
SOURCE_LINE = f"deb [signed-by={KEY}] https://downloads.claude.ai/claude-code/apt/stable stable main\n"
UPDATES = Path("/etc/apt/apt.conf.d/52geeknet-repair")
SSH = Path("/etc/ssh/sshd_config.d/10-geeknet-studio.conf")      # before cloud-init's 50-: the first value counts
SSH_TEXT = """# Written by geeknet-repair. Passwords are accepted only from the local network or a VPN.
PermitRootLogin no
MaxAuthTries 3
PasswordAuthentication no
KbdInteractiveAuthentication no
Match Address 10.0.0.0/8,172.16.0.0/12,192.168.0.0/16,100.64.0.0/10,fe80::/10,fc00::/7,127.0.0.0/8
    PasswordAuthentication yes
"""
GUARD = Path("/etc/fail2ban/jail.d/geeknet-studio.conf")
GUARD_TEXT = """# Written by geeknet-repair. An address that guesses passwords is kept out for an hour.
[sshd]
enabled = true
backend = systemd
banaction = nftables-allports
maxretry = 6
findtime = 10m
bantime = 1h
"""
PROGRAM = "https://github.com/calltech513971754-glitch/GeekNet-Studio.git"
HERE = Path(__file__).resolve().parent


def run(*command, **more):
    return subprocess.run(command, check=True, **more)


def fingerprints(key):
    """Of the main keys in a file. A subkey belongs to the one before it."""
    with tempfile.TemporaryDirectory() as home:
        found = subprocess.run(["gpg", "--homedir", home, "--batch", "--with-colons", "--show-keys", str(key)],
                               capture_output=True, text=True, check=True).stdout
    return re.findall(r"^pub:.*\n(?:(?!fpr:|pub:).*\n)*fpr:+([0-9A-F]+):", found, re.M)


def install():
    """Claude Code as Anthropic publishes it, and what is needed to send a fix to GitHub."""
    os.environ["DEBIAN_FRONTEND"] = "noninteractive"
    with tempfile.NamedTemporaryFile(dir="/tmp", suffix=".asc") as coming:
        with urllib.request.urlopen(KEY_URL, timeout=30) as response:
            coming.write(response.read(100_000))
        coming.flush()
        if fingerprints(coming.name) != [FINGERPRINT]:
            sys.exit("  The key of the package source is not Anthropic's. Nothing was installed.")
        KEY.parent.mkdir(mode=0o755, exist_ok=True)
        shutil.copyfile(coming.name, KEY)
    KEY.chmod(0o644)
    SOURCE.write_text(SOURCE_LINE, encoding="ascii")
    SOURCE.chmod(0o644)
    UPDATES.write_text('// Written by geeknet-repair\nUnattended-Upgrade::Origins-Pattern:: "site=downloads.claude.ai";\n', encoding="ascii")
    run("apt-get", "-q", "update", stdout=subprocess.DEVNULL)
    run("apt-get", "-q", "install", "-y", "--no-install-recommends", "claude-code", "git", "gh", stdout=subprocess.DEVNULL)


def guard_ssh():
    """MaxAuthTries limits one connection, and a program that guesses opens as many as it wants."""
    run("apt-get", "-q", "install", "-y", "--no-install-recommends", "fail2ban", "python3-systemd", "nftables", stdout=subprocess.DEVNULL)
    GUARD.write_text(GUARD_TEXT, encoding="ascii")
    run("systemctl", "enable", "fail2ban", stderr=subprocess.DEVNULL)
    run("systemctl", "restart", "fail2ban")


def open_ssh():
    if not Path("/usr/sbin/sshd").exists():
        run("apt-get", "-q", "install", "-y", "--no-install-recommends", "openssh-server", stdout=subprocess.DEVNULL)
    guard_ssh()         # before anybody can connect
    SSH.write_text(SSH_TEXT, encoding="ascii")
    SSH.chmod(0o600)
    Path("/run/sshd").mkdir(mode=0o755, exist_ok=True)
    run("sshd", "-t")
    run("systemctl", "enable", "--now", "ssh.socket", stderr=subprocess.DEVNULL)
    subprocess.run(["systemctl", "try-restart", "ssh.service"], check=False)


def setup():
    print("  Installing Claude Code from Anthropic. This takes a few minutes...", flush=True)
    install()
    open_ssh()
    people = [line.split(":")[0] for line in Path("/etc/passwd").read_text(encoding="utf-8").splitlines()
              if 1000 <= int(line.split(":")[2]) < 60000]
    address = subprocess.run(["hostname", "-I"], capture_output=True, text=True, check=False).stdout.split()
    print("\n  Ready. From another computer on this network, in its terminal:")
    print(f"\n      ssh {people[0] if people else 'USER'}@{address[0] if address else 'ADDRESS'}")
    print("      geeknet-repair\n")


def turn_off():
    SSH.unlink(missing_ok=True)
    GUARD.unlink(missing_ok=True)
    subprocess.run(["systemctl", "disable", "--now", "ssh.socket", "ssh.service"], check=False, stderr=subprocess.DEVNULL)
    subprocess.run(["apt-get", "-q", "remove", "-y", "claude-code"], check=False, stdout=subprocess.DEVNULL)
    for path in (SOURCE, KEY, UPDATES):
        path.unlink(missing_ok=True)
    print("  SSH is off and Claude Code is removed. Each person signs out by deleting ~/.claude")


def start(arguments):
    """A copy of the program in the person's own folder. The studio runs from another one, so nothing
    that is tried here touches the broadcast."""
    if not shutil.which("claude") or not shutil.which("git"):
        print("  Claude Code is not installed yet.")
        run("sudo", "geeknet-repair", "setup")
    folder = Path.home() / "geeknet-studio"
    if not folder.exists():
        print("  Getting the studio's program...", flush=True)
        run("git", "clone", "-q", PROGRAM, str(folder))
    else:       # what somebody is working on stays as it is
        subprocess.run(["git", "-C", str(folder), "pull", "-q", "--ff-only"], check=False, stderr=subprocess.DEVNULL)
    os.chdir(folder)
    os.execvp("claude", ["claude", "--append-system-prompt", (HERE / "repair.md").read_text(encoding="utf-8"), *arguments])


def main():
    arguments = sys.argv[1:]
    try:
        if arguments in (["setup"], ["off"]):
            if os.geteuid() != 0:
                sys.exit(f"Run: sudo geeknet-repair {arguments[0]}")
            (setup if arguments == ["setup"] else turn_off)()
        elif os.geteuid() == 0:
            sys.exit("Run it without sudo: geeknet-repair")
        else:
            start(arguments)
    except (OSError, subprocess.CalledProcessError) as error:
        sys.exit(f"  That did not work: {error}\n  Check the internet connection, then try again: "
                 + ("geeknet-repair" if os.geteuid() else "sudo geeknet-repair setup"))
    except KeyboardInterrupt:
        sys.exit(130)


if __name__ == "__main__":
    main()
