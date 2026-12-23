"""Drive nexus-system-demo: send commands, wait for JSON lines."""
import json
import queue
import subprocess
import threading
import time


class Demo:
    def __init__(self, path, services, env=None, log=None):
        self.log = open(log, "a") if log else None
        self.proc = subprocess.Popen(
            [path, *services], stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env, text=True
        )
        self.lines = queue.Queue()
        self.state = {}
        self.events = []
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        for line in self.proc.stdout:
            if self.log:
                self.log.write(line)
                self.log.flush()
            self.lines.put(json.loads(line))

    def send(self, svc, cmd, **fields):
        self.proc.stdin.write(json.dumps({"svc": svc, "cmd": cmd, **fields}) + "\n")
        self.proc.stdin.flush()

    def pump(self, timeout):
        try:
            message = self.lines.get(timeout=timeout)
        except queue.Empty:
            return None
        if "state" in message:
            self.state[message["svc"]] = message["state"]
        if "event" in message:
            self.events.append((message["svc"], message["event"]))
        return message

    def wait(self, what, test, timeout=10):
        """Until test(self) is truthy; returns that."""
        end = time.time() + timeout
        while True:
            try:
                found = test(self)
            except (KeyError, IndexError, TypeError, StopIteration):
                found = None
            if found:
                return found
            left = end - time.time()
            if left <= 0:
                raise AssertionError(
                    f"timed out waiting for {what}; state={json.dumps(self.state)[:3000]} events={self.events[-8:]}"
                )
            self.pump(min(left, 0.2))

    def event(self, svc, kind, timeout=10, **fields):
        def find(d):
            for i, (s, e) in enumerate(d.events):
                if s == svc and e.get("type") == kind and all(e.get(k) == v for k, v in fields.items()):
                    return d.events.pop(i)[1]
            return None

        return self.wait(f"event {svc}/{kind} {fields}", find, timeout)

    def message(self, what, test, timeout=10):
        """A line that is neither state nor event."""
        end = time.time() + timeout
        while time.time() < end:
            m = self.pump(0.2)
            if m and test(m):
                return m
        raise AssertionError(f"timed out waiting for {what}")

    def close(self):
        if self.proc.poll() is None:
            self.proc.kill()
            self.proc.wait()


def usage(pid, seconds):
    """Context switches and CPU ticks of every thread over `seconds`, and memory."""
    import os

    def sample():
        total = {}
        for tid in os.listdir(f"/proc/{pid}/task"):
            with open(f"/proc/{pid}/task/{tid}/status") as f:
                status = dict(line.split(":", 1) for line in f)
            with open(f"/proc/{pid}/task/{tid}/stat") as f:
                stat = f.read().rsplit(")", 1)[1].split()
            total[tid] = (
                status["Name"].strip(),
                int(status["voluntary_ctxt_switches"]) + int(status["nonvoluntary_ctxt_switches"]),
                int(stat[11]) + int(stat[12]),
            )
        return total

    before = sample()
    time.sleep(seconds)
    after = sample()
    woken = {v[0]: v[1] - before.get(k, (0, 0, 0))[1] for k, v in after.items()}
    ticks = sum(v[2] - before.get(k, (0, 0, 0))[2] for k, v in after.items())
    with open(f"/proc/{pid}/smaps_rollup") as f:
        memory = {line.split(":")[0]: int(line.split()[1]) for line in f if line.startswith(("Rss", "Pss", "Private_Dirty"))}
    return {
        "seconds": seconds,
        "wakeups": sum(woken.values()),
        "woken_threads": {k: v for k, v in woken.items() if v},
        "cpu_ms": ticks * 1000 // os.sysconf("SC_CLK_TCK"),
        "threads": len(after),
        "memory_kb": memory,
    }
