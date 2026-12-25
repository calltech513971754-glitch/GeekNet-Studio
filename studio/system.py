"""How this computer is doing: load, memory, heat, disk and network, from /proc and /sys."""

import os
import platform
import subprocess
import threading
import time
from pathlib import Path

SENSORS = ("coretemp", "k10temp", "zenpower", "cpu_thermal", "acpitz")
KEEP_SECONDS = 2        # several people may look at once


def _cpu_ticks():
    fields = [int(value) for value in Path("/proc/stat").read_text().split("\n", 1)[0].split()[1:9]]
    return sum(fields), fields[3] + fields[4]       # all of them, and those with nothing to do


def _network_bytes():
    """Sent and received by the real network devices, without what stays inside this computer."""
    sent = received = 0
    for line in Path("/proc/net/dev").read_text().splitlines()[2:]:
        name, _, numbers = line.partition(":")
        if os.path.exists(f"/sys/class/net/{name.strip()}/device"):
            fields = numbers.split()
            received, sent = received + int(fields[0]), sent + int(fields[8])
    return sent, received


def _memory():
    found = dict(line.split(":") for line in Path("/proc/meminfo").read_text().splitlines())
    total, free = (int(found[key].split()[0]) * 1024 for key in ("MemTotal", "MemAvailable"))
    return {"used": total - free, "total": total}


def _heat():
    """Of the processor, in degrees; None where the computer does not tell, such as a virtual one."""
    found = {}
    for folder in Path("/sys/class/hwmon").glob("hwmon*"):
        try:
            name = (folder / "name").read_text().strip()
            found[name] = max(int(path.read_text()) for path in folder.glob("temp*_input")) / 1000
        except (OSError, ValueError):
            continue
    return next((round(found[name]) for name in SENSORS if 0 < found.get(name, 0) < 130), None)


def _video_fixes():
    """Whether FFmpeg has Ubuntu's security fixes, which come only through Ubuntu Pro. FFmpeg opens
    whatever cameras, uploads and web addresses send. None where nobody can tell."""
    try:
        found = subprocess.run(["dpkg-query", "-W", "-f", "${Version}", "ffmpeg"], capture_output=True, text=True, timeout=10, check=True).stdout
        return "esm" in found if platform.freedesktop_os_release().get("ID") == "ubuntu" else None
    except (OSError, subprocess.SubprocessError):
        return None


class System:
    def __init__(self):
        self.lock = threading.Lock()
        self.before = (time.monotonic(), _cpu_ticks(), _network_bytes())
        self.found, self.until = {}, 0.0
        self.video_fixes, self.video_until = None, 0.0

    def read(self):
        with self.lock:
            now = time.monotonic()
            if now < self.until:
                return self.found
            (then, (all_then, idle_then), (sent_then, received_then)) = self.before
            ticks, network = _cpu_ticks(), _network_bytes()
            self.before = (now, ticks, network)
            seconds = max(now - then, 0.001)
            if now >= self.video_until:         # it changes only when somebody updates the computer
                self.video_fixes, self.video_until = _video_fixes(), now + 600
            self.found = {
                "video_fixes": self.video_fixes,
                "cpu": round(100 * (1 - (ticks[1] - idle_then) / max(ticks[0] - all_then, 1))), "cores": os.cpu_count(),
                "memory": _memory(), "heat": _heat(),
                "sent": max(0, round((network[0] - sent_then) / seconds / 125)), "received": max(0, round((network[1] - received_then) / seconds / 125)),
                "up": float(Path("/proc/uptime").read_text().split()[0])}
            self.until = now + KEEP_SECONDS
            return self.found
