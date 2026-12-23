#!/usr/bin/env python3
"""Boots CLOS in QEMU and checks what it really does.

Every test gets its own ISO and its own virtual machine. The tests press keys
through QEMU's monitor, read the kernel's serial log and take screenshots.

    boot_tests.py <kernel> <programs> <test programs> <test certificates>
        [--only NAME] [--screenshots DIR] [--jobs N]
"""

import argparse
import concurrent.futures
import json
import os
import pathlib
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time

from fake_services import GOOD_KEY, Service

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
        defaults = {"-machine": "q35", "-m": "512M", "-vga": "std", "-nic": "none"}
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

    def look_inside(self):
        """Registers and mapped memory, as QEMU sees them from the outside."""
        self.command("stop")
        try:
            registers, memory = (
                self.command("human-monitor-command", **{"command-line": line})
                for line in ("info registers", "info mem")
            )
        finally:
            self.command("cont")
        ranges = [
            (int(start, 16), access)
            for start, access in re.findall(r"^(\w{16})-\w{16} \w{16} (\S{3})", memory, re.M)
        ]
        values = dict(re.findall(r"\b(CPL|CR3|CR4)=(\w+)", registers))
        values["CS"] = re.search(r"^CS =(\w+)", registers, re.M)[1]
        return {name: int(value, 16) for name, value in values.items()}, ranges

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


def boot_test(name, cmdline="", resolution="1280x800", uefi=True, prepare=None, **options):
    """Registers a test. `prepare` can change the directory with the programs."""
    options = {f"-{key}": value for key, value in options.items()}

    def register(function):
        TESTS[name] = (function, cmdline, resolution, uefi, prepare, options)
        return function

    return register


NETWORK = {"nic": "user,model=virtio-net-pci", "device": "virtio-rng-pci"}

# Tests that talk to the fake services: host that they stand for, whether the
# programs trust them, and the key that CLOS gets.
SERVICES = {}


def service_test(name, host, start="", trusted=True, key=None):
    cmdline = f"clos.mirror clos.test.host={host}=10.0.2.2:@PORT@"
    if start:
        cmdline += f" clos.start={start}"
    SERVICES[name] = (trusted, key)
    return boot_test(name, cmdline=cmdline, uefi=False, **NETWORK)


def ask(vm, question, *expected):
    """Asks a chat program something."""
    vm.type(question + "\n")
    vm.expect(question + "\n", 15)
    for text in expected:
        vm.expect(text, 20)
    vm.expect("\n> ", 20)


@service_test("chat", "api.anthropic.com", start="claude", key=GOOD_KEY)
def chat(vm):
    vm.expect("Claude on CLOS", BOOT_TIMEOUT)
    vm.expect("\n> ", 10)
    ask(vm, "hola", "¡Hola! Soy un servidor de prueba.")
    vm.screenshot("chat")
    ask(vm, "busy", "try later (529: Overloaded)")
    ask(vm, "refuse", "declined")
    ask(vm, "cut", "It did not work")
    ask(vm, "slow", "The answer took a while.")
    # Only the two exchanges that worked are part of the conversation.
    ask(vm, "count", "This request has 5 messages.")
    ask(vm, "/usage", "tokens sent")
    ask(vm, "/new", "starts over")
    ask(vm, "count", "This request has 1 messages.")
    ask(vm, "/model haiku", "claude-haiku-5-5")
    ask(vm, "long", "word1499 END")
    time.sleep(0.3)
    vm.screenshot("chat-long")
    vm.type("/exit\n")
    vm.expect("claude ended")
    vm.run("audit", "claude: connect to api.anthropic.com")

    questions = [body for path, _, body in vm.service.requests if path == "/v1/messages"]
    counting = questions[5]
    thinking = {"type": "thinking", "thinking": "", "signature": "signed"}
    if counting["messages"][1]["content"][0] != thinking:
        raise Failure(f"the thinking block changed: {counting['messages'][1]}")
    if (counting["model"], questions[-1]["model"]) != ("claude-opus-5-6", "claude-haiku-5-5"):
        raise Failure("the wrong model was asked")
    if GOOD_KEY in vm.log():
        raise Failure("the key was logged")


@service_test("chat-impostor", "api.anthropic.com", start="claude", trusted=False, key=GOOD_KEY)
def chat_impostor(vm):
    vm.expect("Claude on CLOS", BOOT_TIMEOUT)
    vm.expect("\n> ", 10)
    ask(vm, "hola", "not secure: no known authority vouches for the server")
    vm.screenshot("chat-impostor")
    if vm.service.requests:
        raise Failure(f"the impostor got a request: {vm.service.requests}")


@service_test("chat-key", "api.anthropic.com", start="claude")
def chat_key(vm):
    vm.expect("API key (hidden", BOOT_TIMEOUT)
    vm.type("wrong-key\n")
    vm.expect("\n> ", 10)
    vm.type("hola\n")
    vm.expect("not accepted: invalid test key", 20)
    vm.expect("API key (hidden")
    vm.type(GOOD_KEY[:-1])
    time.sleep(0.3)
    vm.screenshot("chat-key")
    vm.type(GOOD_KEY[-1] + "\n")
    vm.expect("Ask again")
    ask(vm, "hola", "¡Hola!")
    if GOOD_KEY in vm.log() or "wrong-key" in vm.log():
        raise Failure("the key was shown")
    vm.press("ctrl", "c")
    vm.expect("claude was stopped")
    vm.run("claude", "API key (hidden")
    vm.type("\n")
    vm.expect("claude ended")
    vm.run("echo back in the shell", "back in the shell")


@service_test("chatgpt", "api.openai.com", key=GOOD_KEY)
def chatgpt(vm):
    vm.wait_for_desktop()
    vm.type("chatgpt\n")
    vm.expect("ChatGPT on CLOS")
    vm.expect("\n> ", 10)
    ask(vm, "hola", "¡Hola! Soy un servidor de prueba.")
    ask(vm, "count", "This request has 3 messages.")
    path, headers, body = vm.service.requests[-1]
    if path != "/v1/responses" or body["store"] or body["input"][2]["role"] != "assistant":
        raise Failure(f"unexpected request: {path} {body}")


@service_test("fetch", "page.example")
def fetch(vm):
    vm.wait_for_desktop()
    vm.run("fetch page.example/a?b=1", "page.example answered 200", "Test page", "Caf", "& caña")
    vm.run("fetch other.example", "It did not work", "ended with code 1")
    vm.run("fetch 10.0.2.2", "It did not work", "ended with code 1")
    path, headers, _ = vm.service.requests[0]
    if path != "/a?b=1" or headers["Host"] != "page.example":
        raise Failure(f"unexpected request: {path} {headers}")


@boot_test("network", cmdline="clos.mirror", **NETWORK)
def network(vm):
    vm.expect("secure sources: virtio", BOOT_TIMEOUT)
    vm.expect("[ ok ] Starting the network")
    vm.wait_for_desktop()
    vm.expect("address 10.0.2.15")
    vm.run("net", "virtio", "10.0.2.15/24", "10.0.2.2", "10.0.2.3")
    vm.run("services", "running  Network")
    vm.run("lookup 10.0.2.2", "not the name of a server")
    vm.run("run probe network", "3 of 3 attempts were denied.")
    vm.run("audit", "probe: use the network", "probe: use credentials")


@boot_test("network-missing", cmdline="clos.mirror clos.start=claude", uefi=False)
def network_missing(vm):
    vm.expect("[warn] Starting the network: no network card", BOOT_TIMEOUT)
    vm.expect("API key (hidden", BOOT_TIMEOUT)
    vm.type("some-key\n")
    vm.expect("\n> ")
    ask(vm, "hola", "this machine has no network connection")
    vm.type("/exit\n")
    vm.run("net", "no network card")


@boot_test("randomness-missing", cmdline="clos.mirror", uefi=False, nic=NETWORK["nic"])
def randomness_missing(vm):
    vm.expect("secure sources: none", BOOT_TIMEOUT)
    vm.expect("[warn] Starting the network: no secure source of randomness")
    vm.wait_for_desktop()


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
    vm.run("version", "CLOS 0.3.0")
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
    vm.expect("version \nCLOS 0.3.0")
    vm.type("eco one")
    for _ in range(5):
        vm.press("left")
    vm.type("h\n")
    vm.expect("echo one\none")
    vm.press("up")
    vm.press("up")
    vm.press("ret")
    vm.expect("version \nCLOS 0.3.0")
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


@boot_test("appearance", cmdline="clos.mirror")
def appearance(vm):
    vm.wait_for_desktop()
    for name, *commands in (
        ("clay", "theme clay"),
        ("graphite-waves", "theme graphite", "wallpaper waves"),
        ("custom", "theme orange", "wallpaper gradient orange gray"),
        ("ocean-light-dots", "theme ocean light", "wallpaper default", "wallpaper dots"),
    ):
        vm.run("clear")
        for command in commands:
            vm.run(command, "wallpaper\n")
        vm.run("theme", "(current)", "Example")
        time.sleep(0.5)
        vm.screenshot(f"look-{name}")
    vm.run("theme codex dark", "graphite dark theme")
    vm.run("accent #f80", "wallpaper\n")
    vm.run("wallpaper mauve", "not a color")
    vm.run("theme nothing", "no theme called")


@boot_test(
    "appearance-boot",
    cmdline="clos.theme=claude,light clos.accent=nonsense clos.wallpaper=waves,naranja,gris",
)
def appearance_boot(vm):
    vm.expect("nonsense is not a color", BOOT_TIMEOUT)
    vm.wait_for_desktop()
    time.sleep(0.5)
    vm.screenshot("look-boot")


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


KERNEL = 0xFFFF_FFFF_8000_0000
UPPER_HALF = 0xFFFF_8000_0000_0000


def pages_in_use(vm):
    return int(re.findall(r"ended, (\d+) pages in use", vm.log())[-1])


def probe(vm, arguments, *expected):
    """Runs an experiment and checks that CLOS goes on without losing memory."""
    vm.run(f"run probe {arguments}", "probe started", *expected)
    vm.run("echo still here", "still here")
    if "NOT STOPPED" in vm.log():
        raise Failure(f"nobody stopped the program: {arguments}")


@boot_test("programs", cmdline="clos.mirror")
def programs(vm):
    vm.wait_for_desktop()
    vm.run("ls /programs", "hello", "read-only", "probe", "read-only")
    vm.run("run hello", "Hello from user mode!", "in ring 3", "CLOS 0.3.0", "pages in use")
    pages = pages_in_use(vm)
    vm.run("run hello one  two", "You said: one two", "pages in use")
    vm.run("run probe", "Usage", "read kernel memory", "pages in use")
    vm.screenshot("programs")
    vm.run("run probe exit", "probe ended with code 7.")
    vm.run("run probe panic", "panic: as requested", "probe ended with code 101.")
    for _ in range(2):
        vm.run("run probe clean", "0 bytes were left behind.", "pages in use")
    if pages_in_use(vm) != pages:
        raise Failure(f"{pages} pages were in use, now {pages_in_use(vm)}")
    vm.run("run nothing", "no such file")
    vm.run("run /README", "only the programs in /programs can be run")
    vm.run("audit", "allowed", "run hello")


@boot_test("programs-bios", cmdline="clos.mirror", uefi=False, m="64M")
def programs_bios(vm):
    vm.wait_for_desktop()
    vm.run("run hello", "in ring 3", "pages in use")
    probe(vm, "read", "error=0x5 ", "pages in use")


@boot_test("ring-3", cmdline="clos.mirror")
def ring_3(vm):
    """QEMU confirms from the outside what the kernel and the program say."""
    vm.wait_for_desktop()
    kernel, memory = vm.look_inside()
    if kernel["CPL"] != 0 or any(start < UPPER_HALF or "u" in access for start, access in memory):
        raise Failure(f"the kernel should be alone: {kernel} {memory}")

    vm.run("run probe loop", "probe started")
    for _ in range(40):
        program, memory = vm.look_inside()
        if program["CPL"] == 3:
            break
        time.sleep(0.05)
    if program["CPL"] != 3 or program["CS"] & 3 != 3:
        raise Failure(f"the program does not run in ring 3: {program}")
    if program["CR3"] == kernel["CR3"]:
        raise Failure("the program shares the address space of the kernel")
    lower = [access for start, access in memory if start < UPPER_HALF]
    upper = [access for start, access in memory if start >= UPPER_HALF]
    if not lower or not all(access.startswith("u") for access in lower):
        raise Failure(f"the program has no memory of its own: {memory}")
    if not upper or any("u" in access for access in upper):
        raise Failure(f"the program can reach the kernel: {memory}")

    vm.press("ctrl", "c")
    vm.expect("probe was stopped.")
    after, _ = vm.look_inside()
    if after["CPL"] != 0 or after["CR3"] != kernel["CR3"]:
        raise Failure(f"the kernel did not come back: {after}")
    vm.run("run probe flood", "All work and no play")
    time.sleep(1)
    vm.press("ctrl", "c")
    vm.expect("probe was stopped.")
    vm.run("echo still here", "still here")
    vm.run("audit", "stopped", "operator", "probe")


# The error codes are those of the CPU. Bit 0 means that the page exists and its
# protection stopped the access, bit 1 a write, bit 2 that it came from ring 3
# and bit 4 an instruction fetch.
READ, WRITE, EXECUTE = "error=0x5 ", "error=0x7 ", "error=0x15 "


def memory_attacks(vm, attacks):
    vm.wait_for_desktop()
    vm.run("run hello", "pages in use")
    pages = pages_in_use(vm)
    for arguments, error, message in attacks:
        probe(vm, arguments, "page fault (vector 14) " + error, "pages in use", message)
    if pages_in_use(vm) != pages:
        raise Failure(f"{pages} pages were in use, now {pages_in_use(vm)}")
    vm.run("audit", "stopped", "program", "probe: page fault at 0x")


def kernel_attacks(vm):
    memory_attacks(vm, (
        ("read", READ, "it tried to read protected memory at 0xffffffff80000000."),
        ("write", WRITE, "it tried to write to protected memory"),
        ("execute", EXECUTE, "it tried to run protected memory"),
        ("execute ffffffff80001000", EXECUTE, "protected memory at 0xffffffff80001000."),
        # The direct map, and the stack that the kernel uses for this program.
        ("read ffff800000100000", READ, "protected memory"),
        ("write ffff800000100000", WRITE, "protected memory"),
        ("read ffffff0000004000", READ, "protected memory"),
        ("write ffffff0000004000", WRITE, "protected memory"),
    ))  # fmt: skip
    vm.screenshot("isolation")


def program_attacks(vm):
    memory_attacks(vm, (
        ("read 0", "error=0x4 ", "memory that does not exist at 0x0."),
        ("write-code", WRITE, "protected memory at 0x40"),
        ("execute-data", EXECUTE, "it tried to run protected memory"),
        ("stack", "error=0x6 ", "memory that does not exist"),
    ))  # fmt: skip


boot_test("attacks-on-kernel", cmdline="clos.mirror")(kernel_attacks)
boot_test("attacks-on-itself", cmdline="clos.mirror")(program_attacks)


@boot_test("attacks-with-smap", cmdline="clos.mirror", cpu="max")
def attacks_with_smap(vm):
    """The same with the protections that the default CPU of QEMU lacks."""
    vm.expect("SMEP is on", BOOT_TIMEOUT)
    vm.expect("SMAP is on")
    vm.expect("UMIP is on")
    kernel_attacks(vm)
    registers, _ = vm.look_inside()
    for bit, name in ((11, "UMIP"), (20, "SMEP"), (21, "SMAP")):
        if not registers["CR4"] >> bit & 1:
            raise Failure(f"{name} is off")


@boot_test("instruction-attacks", cmdline="clos.mirror")
def instruction_attacks(vm):
    vm.wait_for_desktop()
    protection = "general protection fault (vector 13)"
    for arguments, fault, message in (
        ("halt", protection, "only the kernel may use"),
        ("interrupts", protection, "only the kernel may use"),
        ("port", protection, "only the kernel may use"),
        ("page-tables", protection, "only the kernel may use"),
        ("timer", protection, "only the kernel may use"),
        ("syscall", "invalid opcode (vector 6)", "does not exist"),
        ("float", "device not available (vector 7)", "floating point"),
        ("vector", "invalid opcode (vector 6)", "does not exist"),
        ("divide", "divide error (vector 0)", "divided by zero"),
    ):
        probe(vm, arguments, fault, "pages in use", message)
    vm.run("run hello", "Hello from user mode!")


@boot_test("system-calls", cmdline="clos.mirror")
def system_calls(vm):
    vm.wait_for_desktop()
    vm.run("run probe calls", "two pages\n", "end\n", "25 of 25 answers are right.", "pages in use")
    if "WRONG" in vm.log():
        raise Failure("a system call gave a wrong answer")
    vm.screenshot("system-calls")
    vm.run("audit", "denied", "program", "probe: control power")
    vm.run("run hello", "Hello from user mode!")


def damage_programs(directory):
    good = (directory / "hello").read_bytes()

    def changed(offset, value, size):
        return good[:offset] + value.to_bytes(size, "little") + good[offset + size :]

    first_header = int.from_bytes(good[32:40], "little")
    for name, content in {
        "empty": b"",
        "text": b"#!/bin/sh\necho hello\n",
        "half": good[: len(good) // 2],
        "header": good[:40],
        "object": changed(16, 1, 2),
        "kernel": changed(first_header + 16, KERNEL, 8),
        "null": changed(first_header + 16, 0, 8),
        "huge": changed(first_header + 40, 1 << 40, 8),
        "writable": changed(first_header + 4, 7, 4),
        "start": changed(24, KERNEL, 8),
        "large": good + bytes(4 * 1024 * 1024),
    }.items():
        (directory / name).write_bytes(content)


@boot_test("damaged-programs", cmdline="clos.mirror", prepare=damage_programs)
def damaged_programs(vm):
    vm.expect("program large: the file would be too large", BOOT_TIMEOUT)
    vm.expect("[warn] Preparing files: a program could not be stored")
    vm.wait_for_desktop()
    for name, problem in (
        ("empty", "not a program"),
        ("text", "not a program"),
        ("half", "the program is incomplete"),
        ("header", "the program is incomplete"),
        ("object", "not a program for CLOS"),
        ("kernel", "the program is damaged"),
        ("null", "the program is damaged"),
        ("huge", "the program is damaged"),
        ("writable", "the program could change its own code"),
        ("start", "the program has no valid start"),
        ("large", "no such file"),
    ):
        vm.run(f"run {name}", f"{name}: {problem}")
    if " started, " in vm.log():
        raise Failure("a damaged program was started")
    vm.run("run hello", "Hello from user mode!", "pages in use")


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


def run_test(name, kernel, programs, test_programs, certificates, screenshots):
    function, cmdline, resolution, uefi, prepare, options = TESTS[name]
    trusted, key = SERVICES.get(name, (False, None))
    service = Service(certificates) if name in SERVICES else None
    if service:
        cmdline = cmdline.replace("@PORT@", str(service.port))
    if trusted:
        programs = test_programs
    start = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="clos-") as directory:
        directory = pathlib.Path(directory)
        iso = directory / "clos.iso"
        if key:
            (directory / "key").write_text(key + "\n")
            field = "openai-key" if name == "chatgpt" else "anthropic-key"
            file = f"name=opt/org.clos/{field},file={directory / 'key'}"
            options = {**options, "-fw_cfg": file}
        if prepare:
            programs = shutil.copytree(programs, directory / "programs")
            prepare(programs)
        script = str(ROOT / "scripts/make-iso.sh")
        subprocess.run(
            ["sh", script, str(kernel), str(programs), str(iso), cmdline, resolution],
            check=True, stdout=subprocess.DEVNULL,
        )  # fmt: skip
        vm = Machine(directory, iso, screenshots, name, uefi, options)
        vm.service = service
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
            if service:
                service.stop()
        return problem, time.monotonic() - start


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("kernel", type=pathlib.Path)
    parser.add_argument("programs", type=pathlib.Path)
    parser.add_argument("test_programs", type=pathlib.Path)
    parser.add_argument("certificates", type=pathlib.Path)
    parser.add_argument("--only", action="append", choices=TESTS, metavar="NAME")
    parser.add_argument("--screenshots", type=pathlib.Path)
    # Every virtual machine keeps about one processor busy.
    jobs = min(max((os.cpu_count() or 1) - 2, 2), 12)
    parser.add_argument("--jobs", type=int, default=jobs)
    arguments = parser.parse_args()
    screenshots = arguments.screenshots
    if screenshots:
        screenshots.mkdir(parents=True, exist_ok=True)
        screenshots = screenshots.resolve()

    names = arguments.only or list(TESTS)
    failed = 0
    with concurrent.futures.ThreadPoolExecutor(arguments.jobs) as pool:
        jobs = {
            pool.submit(
                run_test,
                name,
                arguments.kernel.resolve(),
                arguments.programs.resolve(),
                arguments.test_programs.resolve(),
                arguments.certificates.resolve(),
                screenshots,
            ): name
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
