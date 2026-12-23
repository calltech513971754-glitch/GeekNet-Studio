"""The computer's address and the studio's port, chosen on the computer's own screen.

    geeknet-network            ask, and change what was asked for
    geeknet-network first      the same, once, when a new computer starts for the first time

It is in English because the text screen of Linux cannot show Hebrew or Arabic. It is not on the web
pages because a wrong address there would cut the person off from the pages that could correct it.
Standard library only."""

import ipaddress
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

NETPLAN = Path("/etc/netplan")
OWN = NETPLAN / "90-geeknet-studio.yaml"
DATA = Path("/var/lib/geeknet-studio")
DONE = Path("/var/lib/geeknet-studio-update/network-chosen")
CONSOLE = Path("/run/geeknet-studio/console.issue")
SERVICE = "geeknet-studio.service"
STUDIO = "/usr/local/bin/geeknet-studio"
REPAIR = "/usr/local/bin/geeknet-repair"
PORT = 8480


def output(*command):
    return subprocess.run(command, capture_output=True, text=True, check=False).stdout


def found(*command):
    try:
        return json.loads(output("ip", "-j", *command) or "[]")
    except ValueError:
        return []


def connection():
    """The interface that leads out, with its address, or None when no cable or Wi-Fi is connected."""
    for route in found("-4", "route", "show", "default"):
        for link in found("-4", "address", "show", "dev", route["dev"]):
            for address in link["addr_info"]:
                if address.get("scope") == "global":
                    return {"name": route["dev"], "address": f"{address['local']}/{address['prefixlen']}",
                            "gateway": route.get("gateway", ""), "automatic": bool(address.get("dynamic"))}
    return None


def servers(name):
    words = output("resolvectl", "dns", name).partition(":")[2].split()
    return [word for word in words if valid(ipaddress.IPv4Address, word)]


def valid(kind, text):
    try:
        return kind(text)
    except ValueError:
        return None


def server():
    try:
        saved = json.loads((DATA / "server.json").read_text(encoding="utf-8"))
        return saved if isinstance(saved, dict) else {}
    except (OSError, ValueError):
        return {}


def port():
    value = server().get("port", PORT)
    return value if isinstance(value, int) else PORT


def console_text():
    try:
        return CONSOLE.read_text(encoding="ascii")
    except (OSError, ValueError):
        return ""


def read(prompt):
    # input() would write the prompt to the error output, which is the journal at the first start.
    print(prompt, end="", flush=True)
    return input().strip()


def ask(question, default, check, help_text):
    while True:
        answer = read(f"  {question} [{default}]: ") or str(default)
        value = check(answer)
        if value is not None and value is not False:
            return value
        print(f"  {help_text}")


def address_in(text, prefix):
    """192.168.1.50 or 192.168.1.50/24. The network's own size is used when none is written."""
    value = valid(ipaddress.IPv4Interface, text if "/" in text else f"{text}/{prefix}")
    usable = value and value.network.prefixlen <= 30 and value.ip not in (value.network.network_address, value.network.broadcast_address) \
        and not (value.ip.is_loopback or value.ip.is_multicast or value.ip.is_unspecified)
    return value if usable else None


def addresses_in(text):
    values = [valid(ipaddress.IPv4Address, word) for word in re.split(r"[\s,]+", text.strip())]
    return values if values and all(values) else None


def port_in(text):
    return int(text) if text.isdecimal() and 1024 <= int(text) <= 65535 else None


def answers(address, seconds=2):
    return subprocess.run(["ping", "-c", "1", "-W", str(seconds), str(address)], capture_output=True, check=False).returncode == 0


def kind_of(name):
    return "wifis" if Path(f"/sys/class/net/{name}/wireless").exists() else "ethernets"


def settings(name, address=None, gateway=None, dns=()):
    """netplan's file for a fixed address, or for an automatic one when no address is given."""
    lines = ["# Written by geeknet-network", "network:", "  version: 2", f"  {kind_of(name)}:", f"    {name}:"]
    if address is None:
        return "\n".join([*lines, "      dhcp4: true", ""])
    return "\n".join([*lines, "      dhcp4: false", f"      addresses: [{address}]",
                      f"      routes: [{{to: default, via: {gateway}}}]",
                      f"      nameservers: {{addresses: [{', '.join(map(str, dns))}]}}", ""])


def apply(name, text, gateway):
    """Change the network, and put everything back if the router cannot be reached afterwards."""
    with tempfile.TemporaryDirectory() as folder:
        before = Path(folder) / "netplan"
        shutil.copytree(NETPLAN, before)
        good = False
        try:
            # What the installer wrote for this interface would be added to the new address, not replaced.
            for key in ("addresses", "routes", "nameservers", "gateway4"):
                subprocess.run(["netplan", "set", f"{kind_of(name)}.{name}.{key}=null"], capture_output=True, check=False)
            OWN.write_text(text, encoding="ascii")
            OWN.chmod(0o600)
            subprocess.run(["netplan", "apply"], check=True, capture_output=True)
            for _ in range(20):
                here = connection()
                if here and here["name"] == name and (not gateway or answers(gateway, 1)):
                    good = True
                    break
                time.sleep(1)
        except (OSError, subprocess.CalledProcessError):
            pass
        finally:
            if not good:        # also when Ctrl+C is pressed while waiting
                for item in NETPLAN.iterdir():
                    item.unlink()
                shutil.copytree(before, NETPLAN, dirs_exist_ok=True)
                subprocess.run(["netplan", "apply"], capture_output=True, check=False)
        return good


def choose_address(here):
    print(f"\n  This computer's address is {here['address'].partition('/')[0]}"
          f" ({'automatic, it can change' if here['automatic'] else 'fixed'}).")
    print("\n  1  Leave it as it is\n  2  Fixed address (recommended: the link to the studio always stays the same)"
          "\n  3  Automatic address from the router\n")
    choice = ask("Choose", 1, lambda text: text if text in ("1", "2", "3") else None, "Type 1, 2 or 3.")
    if choice == "1":
        return
    if choice == "3":
        done = apply(here["name"], settings(here["name"]), None)
    else:
        current = ipaddress.IPv4Interface(here["address"])
        while True:
            address = ask("Address", current.ip, lambda text: address_in(text, current.network.prefixlen), "For example 192.168.1.50")
            if address.ip == current.ip or not answers(address.ip):
                break
            print("  Another device already uses this address. Choose a different one.")
        gateway = ask("Router (gateway)", here["gateway"], lambda text: (value := valid(ipaddress.IPv4Address, text)) and value in address.network and value,
                      f"The router has to be in the same network, {address.network}")
        dns = ask("DNS servers", ", ".join(servers(here["name"])[:2]) or gateway, addresses_in, "For example 192.168.1.1, 8.8.8.8")
        print("  Changing the address...")
        done = apply(here["name"], settings(here["name"], address, gateway, dns), gateway)
    print("  Done." if done else "  That did not work: the router could not be reached. The address from before is back.")


def choose_port():
    print()
    chosen = ask("Port of the studio", port(), port_in, "A number from 1024 to 65535.")
    if chosen != port():
        subprocess.run([STUDIO, "port", str(chosen)], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["systemctl", "restart", SERVICE], check=False)


def show():
    """Where the studio is, and the code for creating the first administrator."""
    shared = server().get("network")
    for _ in range(45):         # the studio takes a few seconds to start
        address, text = connection(), console_text()
        if not shared or (address and f":{port()}" in text):
            break
        time.sleep(1)
    print("\n  " + "=" * 60)
    if not shared:
        print(f"  The studio opens only on this computer:   http://localhost:{port()}")
        print("  To open it to the network:  sudo geeknet-studio network on")
    elif address:
        print(f"  Open in a browser:   https://{address['address'].partition('/')[0]}:{port()}")
        print("  The browser warns about the certificate the first time.")
    else:
        print("  No network. Connect the cable, then run: sudo geeknet-network")
    code = re.search(r"Setup code:\s+(\S+)", text)
    if code:
        print(f"  Setup code:          {code[1]}")
    print("  " + "=" * 60)
    print("\n  To change this later:  sudo geeknet-network\n")


def choose_repair():
    """No answer is suggested: it opens the computer to the network, so somebody has to mean it."""
    print("  Claude Code can find and fix faults on this computer, for a person who signs in with their"
          "\n  own Claude account. Yes installs it from Anthropic, and lets computers on this network"
          "\n  connect with SSH and the password of this computer. Later: sudo geeknet-repair setup\n")
    while (answer := read("  Install it? (y/n): ").lower()) not in ("y", "n"):
        pass
    if answer == "y":
        subprocess.run([REPAIR, "setup"], check=False)


def main():
    first = sys.argv[1:] == ["first"]
    if os.geteuid() != 0:
        sys.exit("Run: sudo geeknet-network")
    if first:
        print("\033[2J\033[H", end="")
    print("\n  GeekNet Studio: network")
    try:
        for _ in range(30 if first else 1):
            here = connection()
            if here:
                break
            time.sleep(1)
        if here:
            choose_address(here)
        else:
            print("\n  No network connection was found. The studio works again when the cable is connected.")
        choose_port()
        show()
        if first:
            choose_repair()
            read("  Press Enter to finish. ")
    except (KeyboardInterrupt, EOFError):
        print()
        if not first:
            sys.exit(130)
    if first:
        DONE.parent.mkdir(mode=0o755, exist_ok=True)
        DONE.touch()


if __name__ == "__main__":
    main()
