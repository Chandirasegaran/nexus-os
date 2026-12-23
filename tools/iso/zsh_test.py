"""Runs inside the NexusOS root filesystem, as root. Started by test-zsh.sh."""
import os, pty, pwd, re, select, signal, statistics, subprocess, time

USER = "zshtest"
results = []


def check(name, ok, detail=""):
    results.append(ok)
    print(f"  [{'ok' if ok else 'FAIL'}] {name}" + (f": {detail}" if detail else ""))


def sh(cmd):
    return subprocess.run(cmd, shell=True, capture_output=True, text=True)


class Term:
    def __init__(self):
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            os.execv("/usr/bin/setpriv", ["setpriv", f"--reuid={USER}", f"--regid={USER}", "--init-groups",
                     "/usr/bin/env", "-i", f"HOME={home}", f"USER={USER}", "TERM=xterm-256color",
                     "LANG=en_US.UTF-8", "PATH=/usr/bin:/bin", "SHELL=/usr/bin/zsh",
                     "/bin/sh", "-c", "cd; stty cols 120 rows 40; exec /usr/bin/zsh -il"])
        self.raw = ""

    def read(self, seconds=1.5, until=None):
        """Read for `seconds`, or until the pattern `until` shows up."""
        out, end = "", time.time() + seconds
        while time.time() < end:
            if select.select([self.fd], [], [], 0.1)[0]:
                try:
                    data = os.read(self.fd, 65536)
                except OSError:
                    break
                out += data.decode("utf-8", "replace")
                if "\x1b[6n" in out:  # fzf asks where the cursor is
                    os.write(self.fd, b"\x1b[1;1R")
                if until and re.search(until, out):
                    end, until = min(end, time.time() + 0.7), None
        self.raw = out
        return re.sub(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*\x07|\x1b[=>()][0-9A-B]?|\r", "", out)

    def send(self, text, seconds=1.5, until=None):
        os.write(self.fd, text.encode())
        return self.read(seconds, until)

    def close(self):
        os.kill(self.pid, signal.SIGKILL)
        os.waitpid(self.pid, 0)


sh(f"useradd --create-home {USER}")
entry = pwd.getpwnam(USER)
home = entry.pw_dir
check("new account gets zsh (useradd)", entry.pw_shell == "/usr/bin/zsh", entry.pw_shell)
sh("adduser --disabled-password --comment '' zshtest2")
check("new account gets zsh (adduser)", pwd.getpwnam("zshtest2").pw_shell == "/usr/bin/zsh")
check("root uses zsh", pwd.getpwnam("root").pw_shell == "/usr/bin/zsh")
check("/bin/sh is dash, bash installed", os.path.realpath("/bin/sh").endswith("dash") and os.path.exists("/bin/bash"))

t = Term()
first = t.read(5)
errors = re.compile(r"command not found|parse error|no such file|permission denied|bad pattern|not defined|zsh:", re.I)
check("no first-run wizard", "Z Shell configuration function" not in first and "newuser" not in first)
check("starts without errors", not errors.search(first), repr(first[-200:]) if errors.search(first) else "")

sh(f"setpriv --reuid={USER} --regid={USER} --init-groups env HOME={home} sh -c 'mkdir -p {home}/proj/deep/target && cd {home}/proj && git init -q -b trunk && touch a && git add a'")
out = t.send("cd ~/proj\n")
check("prompt shows git branch and state", "trunk+" in out, repr(out[-80:]))
out = t.send("false\n")
check("prompt shows failed exit code", "exit 1" in out)
out = t.send("sleep 3\n", 5)
check("prompt shows time of a slow command", re.search(r"took [345]s", out) is not None)

out = t.send("print -r -- ${+functions[_zsh_autosuggest_start]} ${+functions[_zsh_highlight]} ${+ZSH_HIGHLIGHT_VERSION}\n")
check("suggestions and highlighting loaded", "1 1 1" in out, repr(out[-60:]))
t.send("echo suggestion-marker\n")
out = t.send("echo sugg")
# Right arrow takes the suggestion, Enter runs it.
out = t.send("\x1b[C", 0.7) + t.send("\n")
check("suggestion offered from history and taken with Right", "\nsuggestion-marker\n" in out, repr(out[-120:]))
t.send("nosuchcmd", 1)
check("unknown command is red before Enter", "\x1b[31m" in t.raw)
t.send("\x15", 0.5)

start = time.monotonic()
out = t.send("\x12", 10, until=r"\d+/\d+")
check("Ctrl+R opens fzf", re.search(r"\d+/\d+", out) is not None and "suggestion-marker" in out,
      f"{time.monotonic() - start - 0.7:.1f} s" if re.search(r"\d+/\d+", out) else repr(out[-120:]))
t.send("\x1b", 2)
t.send("\x15", 0.5)

t.send("cd ~/proj/deep/target\n")
t.send("cd /\n")
out = t.send("z targ && pwd\n")
check("z jumps to a used folder", f"{home}/proj/deep/target\n" in out, repr(out[-120:]))

t.send("cd ~\n")
out = t.send("git che\t", 4)
check("Tab menu with descriptions", "checkout" in out and "--" in out, repr(out[-120:]))
t.send("\x03", 0.5)
out = t.send("cd ~/PRO\t\n")
out = t.send("pwd\n")
check("completion ignores case", f"{home}/proj" in out)
t.send("cd ~\n")

t.send(" echo secret-with-space\n")
t.send("echo saved-line\n")
history = open(f"{home}/.zsh_history", errors="replace").read()
check("line starting with a space is not saved", "saved-line" in history and "secret-with-space" not in history)

out = t.send("htop\n", 4)
check("unknown command names the package", "apt install htop" in out, repr(out[-160:]))

t.send("mkdir -p l && touch l/b && printf 'x\\n' > l/f\n")
out = t.send("ls -ltr l; ls -l l; cat l/f; cat -v l/f\n")
check("ls and cat work when typed, with GNU options", not re.search(r"eza:|bat|invalid|error", out.split("\n", 1)[1]), repr(out[-200:]))
out = t.send("whence -w ls cat\n")
check("eza and bat are used when typed", "ls: function" in out and "cat: function" in out)

script = "#!/bin/zsh\nwhence -w ls cat\nls -1 /etc/hostname\ncat /etc/hostname\n"
open("/tmp/s.zsh", "w").write(script)
for shell in ("zsh", "sh"):
    r = sh(f"setpriv --reuid={USER} --regid={USER} --init-groups env -i HOME={home} PATH=/usr/bin:/bin {shell} /tmp/s.zsh")
    ok = "function" not in r.stdout and r.stdout.endswith("/etc/hostname\nnexusos\n")
    check(f"{shell} script using ls and cat is unaffected", ok, "" if ok else repr(r.stdout + r.stderr))

t.send(f"print 'PROMPT=\"mine> \"\\nNEXUS_MINE=1' >> ~/.zshrc; mkdir -p ~/.config/nexus; echo NEXUS_ZSH_ZOXIDE=0 > ~/.config/nexus/zsh.conf\n")
t.close()
t = Term()
out = t.read(4) + t.send("whence -w z\n")
check("~/.zshrc wins over ours", "mine> " in out)
check("a feature can be switched off", "z: none" in out, repr(out[-80:]))
t.close()
os.remove(f"{home}/.config/nexus/zsh.conf")

times = []
for _ in range(21):
    start = time.monotonic()
    r = sh(f"setpriv --reuid={USER} --regid={USER} --init-groups env -i HOME={home} TERM=xterm-256color PATH=/usr/bin:/bin zsh -i -c exit")
    times.append((time.monotonic() - start) * 1000)
median = statistics.median(times[1:])
check("interactive start under 100 ms", median < 100, f"median of 20 = {median:.1f} ms (includes setpriv and env)")
print(f"{'PASS' if all(results) else 'FAIL'} zsh  ({sum(results)}/{len(results)})")
raise SystemExit(0 if all(results) else 1)
