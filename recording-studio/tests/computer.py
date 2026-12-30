"""What the tests do to running programs, as a computer does it that stands still or loses its power. Standard library only."""

import os
import signal
import subprocess
import sys

WINDOWS = sys.platform == "win32"
# In a group of its own, so that all of it can be ended at once, and be asked to stop.
ALONE = {"creationflags": subprocess.CREATE_NEW_PROCESS_GROUP} if WINDOWS else {"start_new_session": True}


def children(program, word=None):
    """The numbers of the programs that this one started; word: only those that were called with it."""
    if not WINDOWS:
        return [int(number) for number in subprocess.run(["pgrep", "-P", str(program), *(["-f", f" {word}$"] if word else [])], capture_output=True, text=True).stdout.split()]
    asked = f"Get-CimInstance Win32_Process -Filter 'ParentProcessId={program}' | ForEach-Object {{ \"$($_.ProcessId) $($_.CommandLine)\" }}"
    lines = subprocess.run(["powershell", "-NoProfile", "-Command", asked], capture_output=True, text=True).stdout.splitlines()
    return [int(line.split()[0]) for line in lines if line.strip() and (word is None or line.rstrip().endswith(f" {word}"))]


def _windows(program, act):
    import ctypes
    kernel, inner = ctypes.WinDLL("kernel32"), ctypes.WinDLL("ntdll")
    kernel.OpenProcess.restype = ctypes.c_void_p
    handle = ctypes.c_void_p(kernel.OpenProcess(0x1FFFFF, False, program))
    assert handle, f"there is no program {program}"
    {"hold": inner.NtSuspendProcess, "go on": inner.NtResumeProcess, "fall": lambda handle: kernel.TerminateProcess(handle, 9)}[act](handle)
    kernel.CloseHandle(handle)


def hold(program):
    """It stands still."""
    _windows(program, "hold") if WINDOWS else os.kill(program, signal.SIGSTOP)


def go_on(program):
    _windows(program, "go on") if WINDOWS else os.kill(program, signal.SIGCONT)


def fall(program):
    """It is gone, without a word."""
    _windows(program, "fall") if WINDOWS else os.kill(program, signal.SIGKILL)


def where(program):
    """What each thread of a program is doing, as a Mac tells it: a call of macOS may not come back. Elsewhere nothing."""
    if sys.platform != "darwin" or not program:
        return ""
    return subprocess.run(["sudo", "-n", "sample", str(program), "1", "-mayDie", "-file", "/dev/stdout"], capture_output=True, text=True).stdout[:12000]


def zeros(path, size):
    """A long file of nothing, which takes no time and no room on the disk."""
    with open(path, "wb") as file:
        if not WINDOWS:
            file.truncate(size)
    if WINDOWS:     # there every single one would be written, and the disk would be busy with them for a while
        subprocess.run(["fsutil", "sparse", "setflag", str(path)], check=True, capture_output=True)
        with open(path, "r+b") as file:
            file.seek(size - 1)
            file.write(b"\0")


def everything(process):
    """The program and all that it started, its engine too."""
    return [process.pid, *children(process.pid)]


def pull_the_plug(process):
    """Everything that runs is gone at once."""
    if WINDOWS:
        for program in everything(process):
            fall(program)
    else:
        os.killpg(process.pid, signal.SIGKILL)
    process.wait()


def stop(process):
    """Asks it to stop, as the system does."""
    process.send_signal(signal.CTRL_BREAK_EVENT) if WINDOWS else process.terminate()
    return process.wait(20)
