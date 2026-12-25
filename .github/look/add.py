"""The recording studio comes onto a computer that the disc of 24 December has installed. Only for a while.
python3 add.py OLD.iso FOLDER [--bios]"""
import importlib
import shutil
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "iso"))
trial = importlib.import_module("try")
old, folder = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
bios = "--bios" in sys.argv
before, after = folder / "before", folder / "after"
FILE = "https://github.com/calltech513971754-glitch/GeekNet-Studio/releases/download/disc-all-2026.12.25-81/geeknet-recording-linux.tar.gz"

sys.argv = ["try.py", str(old), str(before), *(["--bios"] if bios else [])]
try:
    trial.main()
except SystemExit as reason:        # what is wrong with it is known
    print("the earlier disc:", str(reason)[-300:], flush=True)
time.sleep(3)
after.mkdir()
for one in ("disk.qcow2", "vars.fd"):
    shutil.move(before / one, after / one)
ports = {trial.PORT: 8480, trial.OTHER_PORT: 9000, trial.SSH_PORT: 22, trial.RECORDING_PORT: 8490}
computer = trial.Computer(after, "-nic", "user" + "".join(f",hostfwd=tcp:127.0.0.1:{port}-:{inside}" for port, inside in ports.items()), bios=bios)
computer.wait_for(trial.OTHER_PORT, 300)
time.sleep(20)
root = f"echo '{trial.PASSWORD}' | sudo -S -p '' "


def says(command):
    done = trial.over_ssh(after, command)
    print(f"$ {command[:150]}\n{done.stdout[-3500:]}{done.stderr[-1500:]}", flush=True)
    return done


# The earlier trial ended before the last Enter of the first screen, so the question is there again. A person answers it.
for _ in range(4):
    computer.press("ret")
    time.sleep(6)
computer.show("answered")

started = "systemctl show geeknet-studio -p ActiveEnterTimestamp -p NRestarts"
first = says(started).stdout
says(root + "true; free -h; df -h /; " + root + "cat /dev/vcs1 | fold -w 80 | grep -v '^ *$'")
says(f"curl -fsSLO {FILE} && tar -xzf geeknet-recording-linux.tar.gz && ls -la geeknet-recording")
# The way of installing is the one of this branch.
import base64  # noqa: E402
for name in ("install.sh", "system/geeknet-recording"):
    now = base64.b64encode((Path(__file__).resolve().parents[2] / "recording-studio" / name).read_bytes()).decode()
    trial.over_ssh(after, f"echo {now} | base64 -d > geeknet-recording/{name}")
says("sha256sum geeknet-recording/install.sh; grep -c NEEDRESTART_SUSPEND geeknet-recording/install.sh")
done = says(f"(echo '{trial.PASSWORD}'; sleep 1; echo y) > answers; sudo -S -p '' sh geeknet-recording/install.sh < answers")
if done.returncode:
    computer.give_up("the recording studio did not come onto it")
computer.wait_for(trial.RECORDING_PORT, 60)
says("grep -ahE '^(Commandline|Upgrade):' /var/log/apt/history.log | tail -4; " + root + "needrestart -b -r l")
if says(started).stdout != first:
    computer.give_up("the live studio was started anew")
# The power is cut at this moment.
computer.tell("system_reset")
print("the power was cut", flush=True)
time.sleep(5)
computer.wait_for(trial.OTHER_PORT, 300)
time.sleep(20)
says("systemctl is-active geeknet-studio geeknet-recording getty@tty1; ls -l /opt/geeknet-recording /opt/geeknet-recording/releases/* /etc/systemd/system/geeknet-recording.service /usr/local/bin/geeknet-recording "
     "/etc/issue.d /etc/needrestart/conf.d; " + root + "journalctl -b --no-pager -o cat -u geeknet-recording | tail -5")
computer.wait_for(trial.RECORDING_PORT, 60)
says("timeout 20 geeknet-recording 2>&1 | head -20; geeknet-recording version; systemctl --failed --no-legend --plain")
says(root + "cat /dev/vcs1 | fold -w 80 | grep -v '^ *$'")
computer.show("after-the-power-cut")
computer.press("alt+f2")
time.sleep(8)
computer.show("after-alt-and-f2")
says(root + "cat /dev/vcs2 | fold -w 80 | grep -v '^ *$'")
computer.process.kill()
