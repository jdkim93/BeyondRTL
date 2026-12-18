"""Keep Slang's native file access local for remote and Unicode source trees."""
import json
import os
from pathlib import Path
import re
import shutil


_retry = Path("isolate-error.txt").is_file()


def progress(label, done, total, detail=""):
    if os.environ.get("SIW_PROGRESS") and (done % 16 == 0 or done == total or total <= 16):
        try:
            start, end = {
                "Staging RTL files": (0, 85), "Loading dependencies": (0, 10), "Reading top declarations": (85, 100),
                "Checking hierarchy": (10, 15), "Indexing sources": (15, 40),
                "Slang analysis": (45, 60), "Checking cell boundaries": (60, 65),
                "Expanding compilation units": (65, 75), "Resolving port connections": (80, 90),
                "Preparing digital units": (90, 100)
            }.get(label, (0, 0))
            pct = start + (end-start)*done//max(total, 1)
            if total > 1 or label in ("Loading dependencies", "Indexing sources", "Checking instance drivers"):
                label += f" · {done} / {total} · {total-done} remaining"
            if _retry:
                detail = "Recovery 1 / 1 · " + detail
            if detail:
                label = detail.rstrip(" ·") + "\n" + label
            Path("progress.txt").write_text(f"{pct}|{label}", encoding="utf8")
        except OSError:
            pass


def remote(path):
    if os.name != "nt":
        return False
    if path.drive.startswith("\\\\"):
        return True
    import ctypes
    return ctypes.windll.kernel32.GetDriveTypeW(str(path.anchor)) == 4


def stage(request):
    # Discovery and elaboration run in separate processes in a private
    # per-import directory. Reuse one snapshot even if the share disconnects.
    manifest = Path("staged.json")
    if manifest.exists():
        data = json.loads(manifest.read_text(encoding="utf8"))
        top = Path(data["top"])
        return (top, list(map(Path, data["files"])), list(map(Path, data["includes"])),
                {top: Path(data["origin"])})
    top = Path(request["top"]).resolve()
    files = [Path(f).resolve() for f in request["files"]]
    includes = [Path(f).resolve() for f in request.get("includes", [])]
    roots = [top.parent, *includes]
    if not (any(remote(r) for r in roots) or
            any(not str(p).isascii() for p in [top, *files, *includes])):
        return top, files, includes, {}
    # Mirror only HDL and the include files they reference. Keep relative
    # traversal across sibling directories and drives inside our private tree.
    base = Path.cwd() / "source"
    drives = {}
    def local(p):
        drive = drives.setdefault(p.anchor, str(len(drives)))
        return base / drive / Path(*p.parts[1:])

    pending = [top] + [p for p in files if p.suffix.lower() in (".v", ".sv", ".vh", ".svh")]
    for folder in includes:
        local(folder).mkdir(parents=True, exist_ok=True)
        pending.extend(p for p in folder.rglob("*") if p.is_file() and
                       p.suffix.lower() in (".vh", ".svh", ".sv", ".v", ".inc"))
    copied = {}
    pending = list(dict.fromkeys(pending))
    initial = set(pending)
    done = 0
    progress("Staging RTL files", done, len(initial))
    while pending:
        p = pending.pop()
        target = local(p)
        if target in copied:
            continue
        copied[target] = p
        target.parent.mkdir(parents=True, exist_ok=True)
        if not target.exists():
            shutil.copyfile(p, target)
        if p in initial:
            done += 1
            progress("Staging RTL files",done,len(initial))
        for name in re.findall(rb'(?m)^[ \t]*`include\s+"([^"\r\n]+)"', target.read_bytes()):
            inc = Path(os.fsdecode(name))
            if not inc.is_absolute() and not inc.drive and not inc.root:
                for parent in (p.parent, *includes):
                    candidate = (parent / inc).resolve()
                    if candidate.is_file():
                        pending.append(candidate)
                        break
    staged_files = [local(p) for p in files]
    staged_includes = [local(p) for p in includes]
    manifest.write_text(json.dumps(dict(top=str(local(top)), origin=str(top),
        files=list(map(str, staged_files)), includes=list(map(str, staged_includes)))), encoding="utf8")
    return local(top), staged_files, staged_includes, copied
