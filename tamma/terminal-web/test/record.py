"""Record what programs send to a 120x40 terminal, for the demo page.

Run it in a container, so the recordings hold nothing of the computer:

    tar c test/record.py | docker run --rm -i debian:stable-slim sh -c \
      'cd /tmp; tar x; (apt-get update; apt-get install -y python3 vim htop git) >/dev/null 2>&1; \
       python3 test/record.py >&2; tar c web/recordings' | tar x
"""
import fcntl, os, pty, select, signal, struct, subprocess, termios, time

OUT = "web/recordings"
ENV = {"TERM": "xterm-256color", "COLORTERM": "truecolor", "LANG": "C.UTF-8", "HOME": "/tmp", "PATH": os.environ["PATH"], "GIT_PAGER": "cat"}


def record(name, command, keys=(), wait=1.0, cwd="/tmp"):
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(cwd)
        os.execvpe(command[0], command, ENV)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 120, 0, 0))
    os.kill(pid, signal.SIGWINCH)
    data, keys, until = b"", list(keys), time.time() + wait
    while True:
        if select.select([fd], [], [], 0.05)[0]:
            try:
                data += os.read(fd, 65536)
            except OSError:
                break
        elif time.time() > until:
            if not keys:
                break
            os.write(fd, keys.pop(0))
            until = time.time() + wait
    os.kill(pid, signal.SIGKILL)
    os.waitpid(pid, 0)
    open(f"{OUT}/{name}.bin", "wb").write(data)
    print(name, len(data), "bytes")


CODE = '''"""حساب متوسط الدرجات لكل طالب."""
from dataclasses import dataclass, field


@dataclass
class Student:
    """طالب مسجل في المدرسة."""

    name: str  # اسم الطالب
    marks: list[int] = field(default_factory=list)  # الدرجات من 100

    def average(self) -> float:
        # إذا لم توجد درجات نعيد صفرا بدل القسمة على صفر
        if not self.marks:
            return 0.0
        return sum(self.marks) / len(self.marks)


STUDENTS = [
    Student("أحمد", [90, 85, 77]),
    Student("سلمى", [95, 98, 91]),
    Student("John", [70, 65]),
]


def report(students: list[Student]) -> None:
    """طباعة تقرير مختصر، الأعلى أولا."""
    for s in sorted(students, key=Student.average, reverse=True):
        print(f"الطالب {s.name}: المتوسط {s.average():.1f}")


if __name__ == "__main__":
    report(STUDENTS)
'''


def git(*args, day=[0]):
    day[0] += 1
    when = f"2026-01-{day[0]:02d}T10:00:00Z"
    names = {"AUTHOR": "Demo", "COMMITTER": "Demo"}
    env = {**ENV, **{f"GIT_{k}_{p}": v for k, n in names.items() for p, v in (("NAME", n), ("EMAIL", "demo@example.com"), ("DATE", when))}}
    subprocess.run(["git", "-c", "init.defaultBranch=main", "-c", "commit.gpgsign=false", *args], cwd="/tmp/repo", env=env, check=True, capture_output=True)


def repository():
    os.makedirs("/tmp/repo", exist_ok=True)
    git("init")
    commit = lambda message: git("commit", "--allow-empty", "-m", message)
    commit("Initial commit")
    commit("إضافة صفحة الدخول")
    git("checkout", "-b", "feature/بحث")
    commit("البحث في الأرشيف بدون تشكيل")
    commit("Fix the index for long lines")
    git("checkout", "main")
    commit("تحديث README بالعربية")
    git("checkout", "-b", "fix/login")
    commit("إصلاح خطأ في نموذج الدخول")
    git("checkout", "main")
    git("merge", "--no-ff", "-m", "Merge feature/بحث", "feature/بحث")
    commit("Bump version to 1.2.0")
    git("merge", "--no-ff", "-m", "دمج إصلاح الدخول", "fix/login")
    git("tag", "v1.2.0")
    commit("ترجمة رسائل الخطأ")


open("/tmp/درجات.py", "w").write(CODE)
os.makedirs(OUT, exist_ok=True)
repository()
record("vim", ["vim", "-u", "NONE", "-c", "set nocp nu hls cul ruler laststatus=2 termguicolors enc=utf-8 | syntax on | colorscheme habamax", "/tmp/درجات.py"], [b"/marks\r", b"8G"])
sleepers = [subprocess.Popen(["sleep", "60"]) for _ in range(6)]
busy = subprocess.Popen(["sh", "-c", "while :; do :; done"])
record("htop", ["htop", "-d", "5"], wait=2.0)
for p in [*sleepers, busy]:
    p.kill()
record("git", ["git", "log", "--graph", "--color=always", "--all", "--decorate", "--pretty=format:%C(yellow)%h%C(auto)%d%C(reset) %s %C(dim)%ad%C(reset)", "--date=short"], cwd="/tmp/repo")
