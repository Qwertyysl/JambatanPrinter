#!/usr/bin/env python3
"""Uses the app on an emulator as a person would.

run.py <app.apk> <printing.apk> <node example> <output folder> [<release>]

With the folder of a release, the app also updates itself to it.
"""
import json, os, re, subprocess, sys, tempfile, threading, queue, time
import xml.etree.ElementTree as ET

APK, PRINTING, NODE, OUT = sys.argv[1:5]
RELEASE = sys.argv[5] if len(sys.argv) > 5 else None
os.makedirs(OUT, exist_ok=True)
work = tempfile.mkdtemp()
failed = []


def adb(*a, check=True):
    r = subprocess.run(["adb", *a], capture_output=True, timeout=120)
    out = r.stdout.decode(errors="replace")
    if check and r.returncode:
        raise RuntimeError(f"adb {a}: {out}{r.stderr.decode(errors='replace')}")
    return out


def shell(cmd, check=True):
    return adb("shell", cmd, check=check).strip()


def picture(name):
    png = subprocess.run(["adb", "exec-out", "screencap", "-p"], capture_output=True).stdout
    with open(f"{OUT}/{name}.png", "wb") as f:
        f.write(png)


def check(name, ok):
    print("ok     " if ok else "FAILED ", name, flush=True)
    if not ok:
        failed.append(name)
        picture("failed-" + re.sub(r"\W+", "-", name))
        with open(f"{OUT}/failed-" + re.sub(r"\W+", "-", name) + ".xml", "w") as f:
            f.write(ET.tostring(screen(), encoding="unicode"))
    return ok


def screen():
    for _ in range(5):
        shell("uiautomator dump /data/local/tmp/ui.xml", check=False)
        try:
            return ET.fromstring(shell("cat /data/local/tmp/ui.xml", check=False))
        except ET.ParseError:
            time.sleep(1)
    return ET.Element("none")


def find(want):
    """A text, or a resource id that starts with `id/`. Buttons come after a title with the same text."""
    for n in reversed(list(screen().iter("node"))):
        if want.startswith("id/") and n.get("resource-id", "").endswith(":" + want):
            return n
        if want in (n.get("text"), n.get("content-desc")):
            return n
    return None


def wait(want, seconds=30):
    end = time.time() + seconds
    while time.time() < end:
        n = find(want)
        if n is not None:
            return n
        time.sleep(0.5)
    return None


def tap(want, seconds=30, scroll=False):
    n = wait(want, 2 if scroll else seconds)
    for _ in range(8 if scroll else 0):
        if n is not None:
            break
        shell("input swipe 500 1500 500 900 300")
        n = wait(want, 2)
    if n is None:
        check(f"finds {want}", False)
        raise RuntimeError(f"no {want} on the screen")
    x0, y0, x1, y1 = map(int, re.findall(r"\d+", n.get("bounds")))
    shell(f"input tap {(x0 + x1) // 2} {(y0 + y1) // 2}")
    time.sleep(0.7)


def until(seconds, test):
    end = time.time() + seconds
    while time.time() < end:
        if test():
            return True
        time.sleep(1)
    return False


class Computer:
    """The computer with the printer: the real core with a virtual printer."""

    def start(self):
        env = dict(os.environ, JAMBATAN_RELAY="public", RUST_LOG="warn")
        self.p = subprocess.Popen([NODE, f"{work}/host", "PC Kedai", "host"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=open(f"{OUT}/computer.log", "a"), text=True, env=env)
        self.q = queue.Queue()
        threading.Thread(target=lambda p, q: [q.put(l) for l in p.stdout], args=(self.p, self.q), daemon=True).start()

    def stop(self):
        self.p.kill()
        self.p.wait()

    def ask(self, method, args=None):
        self.p.stdin.write(f"{method} {json.dumps(args)}\n")
        self.p.stdin.flush()
        while True:
            l = self.q.get(timeout=20)
            if l[:2] == "= ":
                return json.loads(l[2:])
            if l[:2] == "! ":
                raise RuntimeError(l)

    def done(self, name):
        return [j for j in self.ask("host.jobs") if j["doc_name"] == name and j["state"] == "done"]


def share(name):
    """Another app shares a PDF with Jambatan."""
    shell(f"am start -f 0x10008000 -n test.printing/.Main --es share {name}")


def update():
    server = subprocess.Popen([sys.executable, os.path.join(os.path.dirname(__file__), "../release_server.py"), RELEASE, "8099"])
    try:
        shell("appops set app.jambatan REQUEST_INSTALL_PACKAGES allow")
        when = lambda: shell("dumpsys package app.jambatan | grep lastUpdateTime")
        before = when()
        shell("am start -W -n app.jambatan/.MainActivity --ei page 2")
        tap("Look for updates", scroll=True)
        check("tells about the new version", wait("Version 9.9.9 is out") is not None)
        picture("13-update")
        tap("Update")
        # The app's own button goes while it loads, so this one is Android's.
        time.sleep(3)
        check("Android asks", until(30, lambda: "PackageInstaller" in shell("dumpsys activity activities | grep -m1 ResumedActivity", check=False)))
        picture("14-installer")
        tap("Update")
        check("the new version is installed", until(60, lambda: when() != before))
        tap("Open", 20)
        check("and knows its computer", wait("Printer Kaunter", 60) is not None)
    finally:
        server.kill()


def for_readme(pc):
    """The pictures in the README: the app in Malay, from the first start."""
    for what in "app.jambatan", "com.android.printspooler":
        shell(f"pm clear {what}", check=False)
    shell("pm grant app.jambatan android.permission.POST_NOTIFICATIONS", check=False)
    for what in "app.jambatan", "com.android.printspooler":
        shell(f"cmd locale set-app-locales {what} --user 0 --locales ms", check=False)
    # A status bar without the marks of the emulator.
    shell("settings put global sysui_demo_allowed 1")
    for what in ("enter", "clock -e hhmm 0930", "battery -e level 100 -e plugged false", "notifications -e visible false",
                 "network -e wifi show -e level 4 -e fully true", "network -e mobile hide"):
        shell(f"am broadcast -a com.android.systemui.demo -e command {what}", check=False)
    shell("am start -W -n app.jambatan/.MainActivity")
    check("starts in Malay", wait("Imbas kod QR", 60) is not None)
    picture("readme-1-mula")
    link = pc.ask("host.pair_begin")["link"]
    shell(f"am start -W -a android.intent.action.VIEW -d '{link}'")
    wait("Sambung ke komputer ini?")
    picture("readme-2-sambung")
    tap("Sambung")
    check("shows the printers in Malay", wait("Printer Kaunter", 60) is not None and wait("Sedia", 20) is not None)
    time.sleep(2)
    picture("readme-3-printer")
    share("Invois.pdf")
    wait("Invois.pdf")
    time.sleep(2)
    picture("readme-4-cetak")
    tap("Cetak")
    until(60, lambda: pc.done("Invois.pdf"))
    shell("am start -W -n app.jambatan/.MainActivity --ei page 1")
    time.sleep(3)
    picture("readme-5-kerja")
    shell("am start -f 0x10008000 -n test.printing/.Main --ez letter true")
    tap("id/destination_spinner", 60)
    if wait("Printer Kaunter", 10) is None:
        tap("Semua pencetak…")
    tap("Printer Kaunter", 30)
    time.sleep(4)
    picture("readme-6-dari-app")
    shell("am broadcast -a com.android.systemui.demo -e command exit", check=False)
    # As it was, for whoever comes next.
    shell("input keyevent BACK; input keyevent HOME")
    shell("cmd locale set-app-locales com.android.printspooler --user 0 --locales en-US; pm clear com.android.printspooler", check=False)


def main(pc):
    # It clears the downloads and the app, which nobody wants on a real phone.
    if "1" not in (shell("getprop ro.boot.qemu"), shell("getprop ro.kernel.qemu")):
        sys.exit("this is not an emulator")
    link = pc.ask("host.pair_begin")["link"]
    shell("rm -f /sdcard/Download/*.pdf; content delete --uri content://media/external/downloads", check=False)
    adb("uninstall", "app.jambatan", check=False)
    adb("install", APK)
    adb("install", "-r", PRINTING)
    shell("logcat -c", check=False)
    # Stops the hints that Android shows over a program on its first start.
    shell("settings put secure immersive_mode_confirmations confirmed", check=False)

    print("==== first start", flush=True)
    shell("am start -W -n app.jambatan/.MainActivity")
    check("starts and shows what to do", wait("Scan QR code", 60) is not None)
    picture("1-start")

    print("==== pairing by link", flush=True)
    shell(f"am start -W -a android.intent.action.VIEW -d '{link}'")
    check("asks before it connects", wait("Connect to this computer?") is not None)
    tap("Connect")
    n = wait("Allow", 8)  # notifications, Android 13 and later
    if n is not None:
        tap("Allow")
    check("shows the printers of the computer", wait("Printer Kaunter", 60) is not None)
    picture("2-printers")

    print("==== a shared PDF, on the Wi-Fi", flush=True)
    share("one.pdf")
    check("print screen shows the file", wait("one.pdf") is not None)
    picture("3-print")
    tap("Paper", scroll=True)
    check("own paper size is offered", wait("Custom size") is not None)
    picture("4-paper")
    tap("Custom size")
    for want, value in (("Width", "80"), ("Height", "200")):
        for _ in range(3):
            # The tap can put the cursor into the old number a little later, so
            # this deletes on both sides of it and looks at the result.
            tap(want)
            shell("input keyevent " + "KEYCODE_DEL " * 8 + "KEYCODE_FORWARD_DEL " * 8 + f"; input text {value}")
            if wait(value, 3) is not None:
                break
        else:
            check(f"takes {want} {value}", False)
    picture("5-own-size")
    tap("OK")
    # The button stands above the keyboard and moves down with it. "Back" would
    # leave the page if the keyboard was already going.
    until(5, lambda: "mInputShown=true" not in shell("dumpsys input_method | grep mInputShown", check=False))
    tap("Print")
    check("the PDF is printed", until(60, lambda: pc.done("one.pdf")))
    s = pc.done("one.pdf")[0]["settings"] if pc.done("one.pdf") else {}
    print("  ", s)
    m = s.get("media") or {}
    check("on the paper that was typed in", (m.get("w_um"), m.get("h_um")) == (80000, 200000))

    print("==== Android's own print screen", flush=True)
    shell("am start -f 0x10008000 -n test.printing/.Main")
    tap("id/destination_spinner", 60)
    picture("6-destinations")
    if wait("Printer Kaunter", 10) is None:
        tap("All printers…")
    tap("Printer Kaunter", 30)
    time.sleep(3)
    tap("id/expand_collapse_handle")
    picture("7-android-print")
    tap("id/more_options_button")
    check("more options shows the driver's settings", wait("Colour tone", 20) is not None or wait("Colour", 2) is not None)
    picture("8-more-options")
    tap("Colour tone", scroll=True)
    tap("Vivid")
    tap("OK")
    time.sleep(2)
    tap("id/print_button")
    if wait("Use Jambatan?", 5) is not None:  # Android asks this once per print service
        tap("OK")
    check("a job from another app is printed", until(60, lambda: pc.done("From an app")))
    s = pc.done("From an app")[0]["settings"] if pc.done("From an app") else {}
    print("  ", s)
    check("with the setting from more options", s.get("features", {}).get("vendor:ColorTone") == "vivid")

    print("==== from Wi-Fi to mobile data", flush=True)
    shell("svc wifi disable")
    # Some emulators come up without a mobile network; asking again helps.
    time.sleep(5)
    for i in range(6):
        if until(15, lambda: "none" not in shell("dumpsys connectivity | grep 'Active default network'", check=False)):
            break
        if i % 2 == 0:
            shell("svc data disable; sleep 2; svc data enable")
        else:  # starts the radio anew
            shell("cmd connectivity airplane-mode enable; sleep 3; cmd connectivity airplane-mode disable; sleep 3; svc wifi disable")
    else:
        raise RuntimeError("the emulator has no mobile data")
    share("two.pdf")
    tap("Print", 30)
    check("prints over mobile data", until(90, lambda: pc.done("two.pdf")))
    shell("svc wifi enable")

    print("==== the computer is off for a while", flush=True)
    pc.stop()
    share("three.pdf")
    time.sleep(3)
    tap("Print", 30)
    shell("am start -W -n app.jambatan/.MainActivity --ei page 1")
    check("the job waits on the phone", wait("three.pdf") is not None)
    time.sleep(5)
    picture("9-waiting")
    # The app is in the background when the computer comes back.
    shell("input keyevent HOME")
    time.sleep(20)
    pc.start()
    check("and is printed when the computer is back", until(150, lambda: pc.done("three.pdf")))
    shell("am start -W -n app.jambatan/.MainActivity --ei page 1")
    time.sleep(3)
    picture("10-jobs")

    if RELEASE:
        print("==== a new version", flush=True)
        update()

    print("==== Malay", flush=True)
    shell("cmd locale set-app-locales app.jambatan --user 0 --locales ms", check=False)
    shell("am start -W -n app.jambatan/.MainActivity --ei page 2")
    time.sleep(3)
    picture("11-tetapan")
    shell("am start -W -n app.jambatan/.MainActivity --ei page 0")
    time.sleep(3)
    picture("12-printer")
    print(shell("dumpsys meminfo app.jambatan | grep -E 'TOTAL PSS|TOTAL:'", check=False))
    if RELEASE:
        print("==== pictures for the README", flush=True)
        for_readme(pc)


computer = Computer()
computer.start()
try:
    main(computer)
except Exception as e:  # the log below tells more than a traceback
    print("stopped:", e, flush=True)
    failed.append(str(e))
    picture("stopped")
finally:
    computer.stop()
    with open(f"{OUT}/logcat.txt", "w") as f:
        f.write(adb("logcat", "-d", check=False))
    crash = adb("logcat", "-b", "crash", "-d", check=False)
    if "app.jambatan" in crash:
        failed.append("crashed")
        print(crash)
if failed:
    sys.exit("failed: " + "; ".join(failed))
