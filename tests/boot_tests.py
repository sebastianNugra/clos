#!/usr/bin/env python3
"""Boots CLOS in QEMU and checks what it really does.

Every test gets its own ISO and its own virtual machine. The tests press keys
through QEMU's monitor, read the kernel's serial log and take screenshots.

    boot_tests.py <kernel> [--only NAME] [--screenshots DIR] [--jobs N]
"""

import argparse
import concurrent.futures
import json
import pathlib
import re
import socket
import subprocess
import sys
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
OVMF = "/usr/share/OVMF/OVMF_CODE_4M.fd"
BOOT_TIMEOUT = 45

SHIFTED = dict(zip('~!@#$%^&*()_+{}|:"<>?', "`1234567890-=[]\\;',./"))
QCODES = {
    " ": "spc", "\n": "ret", "\t": "tab", "-": "minus", "=": "equal",
    "[": "bracket_left", "]": "bracket_right", "\\": "backslash",
    ";": "semicolon", "'": "apostrophe", "`": "grave_accent",
    ",": "comma", ".": "dot", "/": "slash",
}  # fmt: skip


class Failure(Exception):
    pass


class Machine:
    """A running virtual machine."""

    def __init__(self, directory, iso, screenshots, name, uefi, options):
        self.log_path = directory / "serial.log"
        self.log_path.touch()
        self.screenshots = screenshots
        self.name = name
        self.events = []
        self.position = 0
        monitor = directory / "qmp"
        command = ["qemu-system-x86_64", "-display", "none", "-cdrom", str(iso)]
        command += ["-serial", f"file:{self.log_path}"]
        command += ["-qmp", f"unix:{monitor},server=on,wait=off"]
        defaults = {"-machine": "q35", "-m": "512M", "-vga": "std"}
        for option, value in {**defaults, **options}.items():
            command += [option, value]
        if uefi:
            command += ["-drive", f"if=pflash,unit=0,format=raw,readonly=on,file={OVMF}"]
        self.process = subprocess.Popen(command, stderr=subprocess.PIPE, text=True)
        self.socket = socket.socket(socket.AF_UNIX)
        deadline = time.monotonic() + 10
        while True:
            try:
                self.socket.connect(str(monitor))
                break
            except OSError:
                if self.process.poll() is not None or time.monotonic() > deadline:
                    self.process.kill()
                    raise Failure(f"QEMU did not start: {self.process.stderr.read()}")
                time.sleep(0.05)
        self.socket.settimeout(10)
        self.reader = self.socket.makefile("r")
        self.reader.readline()
        self.command("qmp_capabilities")

    def command(self, name, **arguments):
        self.socket.sendall(json.dumps({"execute": name, "arguments": arguments}).encode())
        while True:
            line = self.reader.readline()
            if not line:
                raise Failure("QEMU closed the monitor")
            message = json.loads(line)
            if "event" in message:
                self.events.append(message)
            elif "error" in message:
                raise Failure(f"{name}: {message['error']['desc']}")
            else:
                return message["return"]

    def wait_for_event(self, name, reason, timeout=15):
        def found():
            return any(
                event["event"] == name and event["data"].get("reason") == reason
                for event in self.events
            )

        self.socket.settimeout(timeout)
        while not found():
            line = self.reader.readline()
            if not line:
                raise Failure(f"QEMU ended without the event {name} ({reason})")
            message = json.loads(line)
            if "event" in message:
                self.events.append(message)

    def log(self):
        return self.log_path.read_text("utf-8", errors="replace").replace("\r", "")

    def expect(self, text, timeout=10):
        """Waits until `text` appears in the log after the last match."""
        deadline = time.monotonic() + timeout
        while True:
            log = self.log()
            index = log.find(text, self.position)
            if index >= 0:
                self.position = index + len(text)
                return
            if time.monotonic() > deadline:
                recent = log[self.position :][-1500:]
                raise Failure(f"expected {text!r}, but the log continues with:\n{recent}")
            time.sleep(0.05)

    def wait_for_desktop(self):
        self.expect("desktop ready after", BOOT_TIMEOUT)

    def press(self, *keys):
        self.command(
            "send-key",
            keys=[{"type": "qcode", "data": key} for key in keys],
            **{"hold-time": 10},
        )
        time.sleep(0.035)

    def type(self, text):
        for character in text:
            shift = character.isupper() or character in SHIFTED
            character = SHIFTED.get(character, character.lower())
            key = QCODES.get(character, character)
            self.press(*(["shift", key] if shift else [key]))

    def run(self, line, *expected):
        """Types a command and waits for each expected piece of its output."""
        self.type(line + "\n")
        self.expect(line + "\n")
        for text in expected:
            self.expect(text)

    def screenshot(self, name):
        if self.screenshots:
            path = self.screenshots / f"{name}.png"
            self.command("screendump", filename=str(path), format="png")

    def stop(self):
        self.process.kill()
        self.process.communicate()
        self.socket.close()


TESTS = {}


def boot_test(name, cmdline="", resolution="1280x800", uefi=True, **options):
    options = {f"-{key}": value for key, value in options.items()}

    def register(function):
        TESTS[name] = (function, cmdline, resolution, uefi, options)
        return function

    return register


@boot_test("commands-uefi", cmdline="clos.mirror")
def commands(vm):
    vm.expect("[ ok ] Testing memory", BOOT_TIMEOUT)
    vm.screenshot("boot")
    vm.wait_for_desktop()
    for step in (
        "Checking memory protection",
        "Testing memory",
        "Testing interrupts",
        "Reading firmware tables",
        "Connecting the keyboard",
        "Preparing files",
    ):
        if f"[ ok ] {step}" not in vm.log():
            raise Failure(f"boot step did not succeed: {step}")
    time.sleep(0.5)
    vm.screenshot("desktop-dark")
    vm.run("version", "CLOS 0.1.0")
    vm.run("info", "Firmware", "UEFI", "Limine", "1280", "PS/2")
    vm.run("memory", "Physical", "MiB in total", "usable")
    vm.run("uptime", " s")
    vm.run("date", "UTC")
    vm.run('echo "Hello,  World!" (1+1)', "Hello,  World! (1+1)")
    vm.run("ls", "README", "home/", "system/")
    vm.run("write /home/notes hello from CLOS")
    vm.run("cat /home/notes", "hello from CLOS")
    vm.run("rm /system/version", "read-only")
    vm.run("nonsense", "Unknown command: nonsense")
    vm.run("services", "running", "planned")
    vm.run("ask how much memory is left", "is off")
    vm.run("ai on", "no AI model")
    vm.run("ask how much memory is left", "[system.memory]", "Physical")
    vm.run("ask shut the machine down", "Denied")
    vm.run("audit", "denied", "power.off")
    vm.screenshot("shell")


@boot_test("editing", cmdline="clos.mirror")
def editing(vm):
    vm.wait_for_desktop()
    vm.type("vers\t\n")
    vm.expect("version \nCLOS 0.1.0")
    vm.type("eco one")
    for _ in range(5):
        vm.press("left")
    vm.type("h\n")
    vm.expect("echo one\none")
    vm.press("up")
    vm.press("up")
    vm.press("ret")
    vm.expect("version \nCLOS 0.1.0")
    vm.type("discarded")
    vm.press("ctrl", "c")
    vm.run("echo kept", "kept")
    for _ in range(3):
        vm.run("help", "Ctrl+C")
    vm.press("pgup")
    time.sleep(0.3)
    vm.screenshot("scrolled-back")
    vm.run("clear")
    time.sleep(0.3)
    vm.run("theme light", "light theme")
    vm.run("help", "Ctrl+C")
    time.sleep(1.2)
    vm.screenshot("desktop-light")


@boot_test("shutdown-uefi", cmdline="clos.mirror")
def shutdown(vm):
    vm.wait_for_desktop()
    vm.run("shutdown", "Type yes")
    vm.run("no", "Cancelled")
    vm.run("shutdown", "Type yes")
    vm.type("yes\n")
    vm.expect("turning off")
    vm.wait_for_event("SHUTDOWN", "guest-shutdown")


@boot_test("shutdown-bios", cmdline="clos.mirror", uefi=False)
def shutdown_bios(vm):
    vm.wait_for_desktop()
    vm.run("info", "BIOS")
    vm.run("shutdown", "Type yes")
    vm.type("yes\n")
    vm.wait_for_event("SHUTDOWN", "guest-shutdown")


@boot_test("reboot", cmdline="clos.mirror", uefi=False)
def reboot(vm):
    vm.wait_for_desktop()
    vm.run("write /home/lost data")
    vm.run("reboot", "Type yes")
    vm.type("yes\n")
    vm.expect("restarting")
    vm.wait_for_event("RESET", "guest-reset")
    vm.wait_for_desktop()
    vm.run("cat /home/lost", "no such file")


@boot_test("clock", uefi=False)
def clock(vm):
    vm.wait_for_desktop()

    def theme(name):
        vm.type(f"theme {name}\n")
        vm.expect(f"{name} theme")
        line = [line for line in vm.log().splitlines() if f"{name} theme" in line][-1]
        return float(re.match(r"\[\s*([\d.]+)\]", line)[1]), time.monotonic()

    guest_start, host_start = theme("light")
    time.sleep(8)
    guest_end, host_end = theme("dark")
    guest, host = guest_end - guest_start, host_end - host_start
    if abs(guest - host) > host * 0.05:
        raise Failure(f"{host:.2f} s passed, but the kernel counted {guest:.2f} s")


@boot_test("keyboard-latam", cmdline="clos.mirror clos.keyboard=latam")
def keyboard_latam(vm):
    """Presses physical keys, named after their position on a US keyboard."""
    vm.wait_for_desktop()
    vm.run("info", "PS/2, Latin American layout")
    vm.type("echo ")
    for keys in (
        ["shift", "7"],
        ["slash"],
        ["semicolon"],
        ["shift", "semicolon"],
        ["bracket_left"],
        ["a"],
        ["shift", "bracket_left"],
        ["u"],
        ["alt_r", "q"],
        ["less"],
        ["equal"],
    ):
        vm.press(*keys)
    vm.press("ret")
    vm.expect("echo /-ñÑáü@<¿\n/-ñÑáü@<¿\n")
    vm.screenshot("keyboard-latam")
    vm.run("keyboard us", "US layout")
    vm.type("echo ")
    for keys in (["shift", "7"], ["slash"], ["semicolon"], ["ret"]):
        vm.press(*keys)
    vm.expect("echo &/;\n&/;\n")
    vm.run("keyboard latam", "Latin American layout")


@boot_test("keyboard-unknown", cmdline="clos.keyboard=klingon", uefi=False)
def keyboard_unknown(vm):
    vm.expect("unknown keyboard layout: klingon", BOOT_TIMEOUT)
    vm.wait_for_desktop()


@boot_test("no-keyboard", machine="q35,i8042=off")
def no_keyboard(vm):
    vm.expect("[warn] Connecting the keyboard: no PS/2 controller", BOOT_TIMEOUT)
    vm.wait_for_desktop()


@boot_test("no-display", vga="none")
def no_display(vm):
    vm.expect("not available", BOOT_TIMEOUT)
    vm.expect("there is no usable display", 20)


@boot_test("small-screen", cmdline="clos.mirror", resolution="800x600")
def small_screen(vm):
    vm.wait_for_desktop()
    vm.run("info", "800", "600")
    time.sleep(0.5)
    vm.screenshot("small-screen")


@boot_test("little-memory", uefi=False, m="64M")
def little_memory(vm):
    vm.wait_for_desktop()


@boot_test("memory-above-4g", cmdline="clos.mirror", m="5G")
def much_memory(vm):
    vm.wait_for_desktop()
    vm.run("memory", "4.", "GiB in total")


@boot_test("too-little-memory", uefi=False, m="28M")
def too_little_memory(vm):
    vm.expect("*** Kernel panic: not enough memory for the kernel heap", BOOT_TIMEOUT)


def fault_test(fault, *messages):
    @boot_test(f"fault-{fault}", cmdline=f"clos.test={fault}")
    def test(vm):
        vm.expect(f"provoking: {fault}", BOOT_TIMEOUT)
        vm.expect("*** ")
        for message in messages:
            vm.expect(message)
        vm.expect("CLOS has been halted")
        time.sleep(0.5)
        if "NOT CAUGHT" in vm.log():
            raise Failure("the kernel survived the fault")
        vm.screenshot(f"fault-{fault}")


fault_test("panic", "requested by the test suite")
fault_test("page-fault", "page fault (vector 14) at address 0x0000000000000010")
# The error codes prove the reason: bit 0 is a protection violation, bit 1 a
# write and bit 4 an instruction fetch.
fault_test("write-code", "page fault (vector 14)", "error=0x3 ")
fault_test("write-code-alias", "page fault (vector 14)", "error=0x3 ")
fault_test("execute-data", "page fault (vector 14)", "error=0x11 ")
fault_test("stack-overflow", "Kernel stack overflow")
fault_test("invalid-opcode", "invalid opcode (vector 6)")


def run_test(name, kernel, screenshots):
    function, cmdline, resolution, uefi, options = TESTS[name]
    start = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="clos-") as directory:
        directory = pathlib.Path(directory)
        iso = directory / "clos.iso"
        script = str(ROOT / "scripts/make-iso.sh")
        subprocess.run(
            ["sh", script, str(kernel), str(iso), cmdline, resolution],
            check=True, stdout=subprocess.DEVNULL,
        )  # fmt: skip
        vm = Machine(directory, iso, screenshots, name, uefi, options)
        problem = None
        try:
            function(vm)
            unexpected = "*** " in vm.log() and "fault" not in name and "too-little" not in name
            if unexpected:
                problem = "the kernel panicked"
        except (Failure, OSError) as error:
            problem = str(error) or repr(error)
        finally:
            if problem:
                try:
                    vm.screenshot(f"failed-{name}")
                except (Failure, OSError):
                    pass
            vm.stop()
        return problem, time.monotonic() - start


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("kernel", type=pathlib.Path)
    parser.add_argument("--only", action="append", choices=TESTS, metavar="NAME")
    parser.add_argument("--screenshots", type=pathlib.Path)
    parser.add_argument("--jobs", type=int, default=6)
    arguments = parser.parse_args()
    screenshots = arguments.screenshots
    if screenshots:
        screenshots.mkdir(parents=True, exist_ok=True)
        screenshots = screenshots.resolve()

    names = arguments.only or list(TESTS)
    failed = 0
    with concurrent.futures.ThreadPoolExecutor(arguments.jobs) as pool:
        jobs = {
            pool.submit(run_test, name, arguments.kernel.resolve(), screenshots): name
            for name in names
        }
        for job in concurrent.futures.as_completed(jobs):
            problem, seconds = job.result()
            print(f"{'FAIL' if problem else 'ok  '} {jobs[job]:<22} {seconds:5.1f} s", flush=True)
            if problem:
                failed += 1
                print("     " + problem.replace("\n", "\n     "), flush=True)
    print(f"{len(names) - failed} of {len(names)} boot tests passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
