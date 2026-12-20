"""The CPU a running process uses, in exact cycles: PID PARTS SECONDS -> JSON.

Not GetProcessTimes (PowerShell's TotalProcessorTime): that is sampled at the
15.6 ms tick, so PC Monitor's short work counts by luck (the same build read
0.04% and 1.46%). Prints {"cpu": % of one core, "parts": [...]} or {"error"}.
"""
import ctypes
import json
import sys
import time
import winreg
from ctypes import wintypes as w

k = ctypes.WinDLL("kernel32", use_last_error=True)
k.OpenProcess.argtypes, k.OpenProcess.restype = [w.DWORD, w.BOOL, w.DWORD], w.HANDLE
k.QueryProcessCycleTime.argtypes = [w.HANDLE, ctypes.POINTER(ctypes.c_ulonglong)]
k.GetExitCodeProcess.argtypes = [w.HANDLE, ctypes.POINTER(w.DWORD)]
QUERY_LIMITED, STILL_ACTIVE = 0x1000, 259


def read(process):
    code, cycles = w.DWORD(), ctypes.c_ulonglong()
    if not k.GetExitCodeProcess(process, ctypes.byref(code)):
        raise OSError(f"no exit code: error {ctypes.get_last_error()}")
    if code.value != STILL_ACTIVE:
        raise OSError(f"the program has exited with code {code.value}")
    if not k.QueryProcessCycleTime(process, ctypes.byref(cycles)):
        raise OSError(f"no cycle count: error {ctypes.get_last_error()}")
    return time.perf_counter(), cycles.value


def main(pid, parts, seconds):
    with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0") as key:
        hz = winreg.QueryValueEx(key, "~MHz")[0] * 1e6
    process = k.OpenProcess(QUERY_LIMITED, False, pid)
    if not process:
        raise OSError(f"process {pid} is not running: error {ctypes.get_last_error()}")
    marks = [read(process)]
    for _ in range(parts):
        time.sleep(seconds)
        marks.append(read(process))

    def load(a, b):
        return round((b[1] - a[1]) / hz / (b[0] - a[0]) * 100, 2)

    return {"cpu": load(marks[0], marks[-1]), "parts": [load(a, b) for a, b in zip(marks, marks[1:])]}


if __name__ == "__main__":
    try:
        print(json.dumps(main(*map(int, sys.argv[1:4]))))
    except OSError as e:
        print(json.dumps({"error": str(e)}))
