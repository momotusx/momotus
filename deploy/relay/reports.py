"""Error and crash reports for the nightly check (plans/error-reports.md section 9).

On the server, as the service user, read-only (deploy.sh installs this file into /opt/momotus):
    sudo -n -u momotus /usr/bin/python3 -I /opt/momotus/reports.py summary SINCE_MS
        one JSON line with the server's totals, then one per report group received since SINCE_MS
    sudo -n -u momotus /usr/bin/python3 -I /opt/momotus/reports.py show ID
        one stored report, its device and (a playback report) its session and timeline, as JSON

On the Mac, in the nightly check:
    MQ_RELAY_SSH=<ssh target> uv run python -I deploy/relay/reports.py nightly
        writes ~/.local/share/momotus/reports/<date>.md: new groups first, then groups that more than
        doubled, then the rest, walk and debug builds apart. A night with nothing new still writes the
        file with its counts; a failed SSH call writes a file that says so and exits 1. A second run
        on the same day writes <date>-HHMMSS.md (-2, -3 if that name is taken) and keeps the first page,
        unless that page is a failed one: a good run then replaces it.

    python3 -I reports.py --self-test     this file's own rules, on a scratch folder

Reports carry no identifier; `batches` (distinct numbers the relay drew per request) bounds how many
devices a group touched. Notes that go into plans/ cite only grp, kind, where and counts, never a
message or a body. Standard library only.
"""

from __future__ import annotations

import datetime as dt
import json
import os
import re
import shutil
import sqlite3
import subprocess
import sys
import tempfile
from collections.abc import Callable
from pathlib import Path

DB = Path("/var/lib/momotus/reports.sqlite")
REMOTE = "sudo -n -u momotus /usr/bin/python3 -I /opt/momotus/reports.py summary {since}"
HOME = Path.home() / ".local/share/momotus"
OUT = HOME / "reports"
SYMBOLS = HOME / "symbols"
DAY_MS = 24 * 60 * 60 * 1000
HOUR_MS = 60 * 60 * 1000
KEEP_DAYS = 30
# The names this script writes: the day's page, and a later run's page that day.
PAGE = re.compile(r"\d{4}-\d{2}-\d{2}(-\d{6})?(-\d{1,3})?\.md")


def summary(db: Path, since_ms: int) -> list[dict]:
    """The server's totals, then each group received at or after `since_ms` (by receive hour)."""
    conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    try:
        total, stored = conn.execute("SELECT COUNT(*), COALESCE(SUM(length(CAST(body AS BLOB))), 0) FROM report").fetchone()
        since_hour = since_ms // HOUR_MS
        rows = conn.execute(
            """SELECT grp, kind, group_concat(DISTINCT app), group_concat(DISTINCT version),
                      MIN(day * 24 + hour), MAX(day * 24 + hour), SUM(count), COUNT(*),
                      COUNT(DISTINCT batch), (SELECT body FROM report r2 WHERE r2.grp = r.grp ORDER BY id DESC LIMIT 1)
               FROM report r WHERE day * 24 + hour >= ? GROUP BY grp, kind ORDER BY SUM(count) DESC""",
            (since_hour,),
        ).fetchall()
        sessions = plays(conn, since_hour)
    finally:
        conn.close()
    out: list[dict] = [{"server": {"rows": total, "bytes": stored}}]
    for grp, kind, apps, versions, first, last, count, reports, batches, body in rows:
        out.append(
            {
                "grp": grp,
                "kind": kind,
                "apps": sorted((apps or "").split(",")),
                "versions": sorted((versions or "").split(",")),
                "first": first * HOUR_MS,
                "last": last * HOUR_MS,
                "count": count,
                "reports": reports,
                "batches": batches,
                "body": json.loads(body),
                **({"plays": sessions[grp]} if grp in sessions else {}),
            }
        )
    return out


PLAY_COUNTS = ("stalls", "reopens", "recovered", "moves")
PLAY_WORDS = ("played", "startup", "stalledFor", "upstream", "needs", "network")


def plays(conn: sqlite3.Connection, since_hour: int) -> dict[str, dict]:
    """Per playback group, its sessions added up over the window: counters summed, words counted."""
    out: dict[str, dict] = {}
    rows = conn.execute(
        "SELECT grp, body FROM report WHERE kind = 'playback' AND day * 24 + hour >= ?", (since_hour,)
    ).fetchall()
    for grp, body in rows:
        session = json.loads(body).get("report", {}).get("session")
        if not session:
            continue
        acc = out.setdefault(grp, {"sessions": 0, **{key: 0 for key in PLAY_COUNTS}})
        acc["sessions"] += 1
        for key in PLAY_COUNTS:
            acc[key] += session.get(key, 0)
        for key in PLAY_WORDS:
            if word := session.get(key):
                acc.setdefault(key, {})[word] = acc.get(key, {}).get(word, 0) + 1
    return out


def show(db: Path, row: int) -> dict | None:
    """One stored report by its row id, with the hour it came in."""
    conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    try:
        found = conn.execute("SELECT id, day, hour, kind, grp, count, body FROM report WHERE id = ?", (row,)).fetchone()
    finally:
        conn.close()
    if found is None:
        return None
    id_, day, hr, kind, grp, count, body = found
    return {"id": id_, "received": (day * 24 + hr) * HOUR_MS, "kind": kind, "grp": grp, "count": count, "body": json.loads(body)}


def session_words(session: dict) -> str:
    """A play's session in one line: counters, then the words it carries."""
    counts = [f"{key} {session[key]}" for key in ("stalls", "reopens", "recovered", "moves") if session.get(key)]
    words = [
        f"{key} {session[key]}"
        for key in ("played", "startup", "stalledFor", "upstream", "needs", "buffer", "memory", "trim", "network")
        if session.get(key)
    ]
    chain = " > ".join(
        " ".join(f"{key} {link[key]}" for key in ("class", "store", "outcome", "reopens") if link.get(key))
        for link in session.get("chain", [])
    )
    return ", ".join(counts + words + ([f"chain {chain}"] if chain else []))


def timeline(session: dict) -> list[str]:
    return [
        " ".join(str(part) for part in (f"+{e.get('t', 0)}s", e.get("e", ""), e.get("w", ""), e.get("n", ""), e.get("s", "")) if part != "")
        for e in session.get("timeline", [])
    ]


def ssh_summary(since_ms: int) -> list[dict]:
    target = os.environ.get("MQ_RELAY_SSH")
    if not target:
        raise RuntimeError("MQ_RELAY_SSH is not set")
    done = subprocess.run(
        ["ssh", target, REMOTE.format(since=int(since_ms))], capture_output=True, text=True, timeout=120, check=False
    )
    if done.returncode != 0:
        raise RuntimeError(f"ssh exited {done.returncode}: {done.stderr.strip()[:300]}")
    return [json.loads(line) for line in done.stdout.splitlines() if line.strip()]


def retrace(lines: list[str], version: str) -> list[str]:
    """Android frames through R8's retrace with the kept mapping, when both are there."""
    tool = shutil.which("retrace")
    maps = sorted(SYMBOLS.glob(f"android-{version}-*/mapping.txt"))
    if not tool or not maps or not lines:
        return lines
    done = subprocess.run([tool, str(maps[-1])], input="\n".join(lines), capture_output=True, text=True, check=False)
    return done.stdout.splitlines() if done.returncode == 0 and done.stdout else lines


def atos(lines: list[str], app: str, version: str) -> list[str]:
    """Apple frames (`Momotus 0x1a2b`, an offset into the binary's text) through atos with the kept dSYM."""
    dsyms = sorted(SYMBOLS.glob(f"{app}-{version}-*/*.dSYM"))
    if not shutil.which("atos") or not dsyms:
        return lines
    dwarf = next((dsyms[-1] / "Contents/Resources/DWARF").glob("*"), None)
    if dwarf is None:
        return lines
    out = []
    for line in lines:
        parts = line.split()
        if len(parts) == 2 and parts[0] == dwarf.name and parts[1].startswith("0x"):
            address = hex(0x100000000 + int(parts[1], 16))
            done = subprocess.run(
                ["atos", "-arch", "arm64", "-o", str(dwarf), "-l", "0x100000000", address],
                capture_output=True,
                text=True,
                check=False,
            )
            out.append(done.stdout.strip() or line)
        else:
            out.append(line)
    return out


def readable(group: dict) -> list[str]:
    report = group["body"].get("report", {})
    device = group["body"].get("device", {})
    stack = report.get("stack", [])
    app, version = device.get("app", ""), device.get("version", "")
    if app == "android":
        stack = retrace(stack, version)
    elif app in ("ios", "macos"):
        stack = atos(stack, app, version)
    return stack


def hour(ms: int) -> str:
    return dt.datetime.fromtimestamp(ms / 1000, dt.UTC).strftime("%Y-%m-%d %H:00Z")


def line(group: dict) -> str:
    report = group["body"].get("report", {})
    place = report.get("where") or (report.get("stack") or [""])[0]
    if not place:
        # A playback report has no code location: what failed and on which kind of source.
        attempt = (report.get("attempts") or [{}])[0]
        parts = [(report.get("context") or {}).get("failureKind", ""), *(str(v) for v in attempt.values())]
        place = " ".join(p for p in parts if p)
    session = report.get("session")
    return (
        f"`{group['grp']}` {group['kind']} x{group['count']} ({group['batches']} batches) "
        f"{'/'.join(group['apps'])} {', '.join(group['versions'])}: {report.get('message', '')} @ {place}"
        + (f" [{session_words(session)}]" if session else "")
        + (f" {{{plays_words(group['plays'])}}}" if group.get("plays") else "")
    )


def plays_words(plays: dict) -> str:
    """A group's sessions added up, in one line: `3 sessions, reopens 3, network wifi 2 ethernet 1`."""
    counts = [f"{key} {plays[key]}" for key in PLAY_COUNTS if plays.get(key)]
    words = [f"{key} " + " ".join(f"{w} {n}" for w, n in plays[key].items()) for key in PLAY_WORDS if key in plays]
    return ", ".join([f"{plays['sessions']} sessions", *counts, *words])


def render(groups: list[dict], server: dict, seen: set[str], previous: dict[str, int], window: str, ok: str) -> str:
    def channel(g: dict) -> str:
        return g["body"].get("device", {}).get("channel", "release")

    release = [g for g in groups if channel(g) == "release"]
    builds = [g for g in groups if channel(g) != "release"]
    new = [g for g in release if g["grp"] not in seen]
    new.sort(key=lambda g: (-g["count"], -g["batches"]))
    grown = [g for g in release if g["grp"] in seen and g["count"] > 2 * previous.get(g["grp"], g["count"])]
    rest = [g for g in release if g not in new and g not in grown]
    out = [
        f"# Error reports, {window}",
        "",
        f"- SSH: {ok}",
        (
            f"- New groups: {len(new)}; groups this window: {len(release)}; reports this window: "
            f"{sum(g['reports'] for g in groups)}; rows on the server: {server.get('rows', '?')}"
        ),
        "",
        "## New",
        "",
    ]
    for g in new:
        out.append(f"- {line(g)}")
        out.extend(f"    {frame}" for frame in readable(g)[:12])
        log = g["body"].get("report", {}).get("log", [])
        out.extend(f"    log: {entry}" for entry in log[-5:])
        out.extend(f"    {event}" for event in timeline(g["body"].get("report", {}).get("session") or {})[-16:])
    out += ["", "## More than doubled", ""] + [f"- {line(g)}" for g in grown]
    out += ["", "## Known", ""] + [f"- {line(g)}" for g in rest]
    out += ["", "## Walk and debug builds", ""] + [f"- {line(g)}" for g in builds]
    return "\n".join(out) + "\n"


def failed_page(page: Path) -> bool:
    """A page a failed SSH call wrote, or an empty one an interrupted run left: a good run replaces it."""
    text = page.read_text()
    return not text.strip() or any(line.startswith("- SSH: FAILED") for line in text.splitlines()[:4])


def reserve(out: Path, now: dt.datetime) -> Path:
    """The page this run writes, its name taken by exclusive create so two runs never share one.

    The day's page when it is free or a failed run's (that one is replaced); else <date>-HHMMSS.md, then
    <date>-HHMMSS-2.md, -3.md on a clash (two runs in one second).
    """
    day = out / f"{now:%Y-%m-%d}.md"
    if day.exists() and failed_page(day):
        return day
    stamp = f"{now:%Y-%m-%d-%H%M%S}"
    names = [day.name, f"{stamp}.md"] + [f"{stamp}-{n}.md" for n in range(2, 1000)]
    for name in names:
        try:
            (out / name).open("x").close()
        except FileExistsError:
            continue
        return out / name
    raise RuntimeError(f"no free page name for {stamp}")


def nightly(fetch: Callable[[int], list[dict]] = ssh_summary, out: Path = OUT, now: dt.datetime | None = None) -> int:
    now = now or dt.datetime.now(dt.UTC)
    out.mkdir(parents=True, exist_ok=True)
    if sys.platform == "darwin":
        subprocess.run(["tmutil", "addexclusion", str(out)], capture_output=True, check=False)
    state_path, seen_path = out / "state.json", out / "seen.json"
    state = json.loads(state_path.read_text()) if state_path.exists() else {}
    seen = set(json.loads(seen_path.read_text())) if seen_path.exists() else set()
    now_ms = int(now.timestamp() * 1000)
    since = int(state.get("since_ms", now_ms - DAY_MS))
    window = f"{hour(since)} to {hour(now_ms)}"
    # A second run on one day keeps the first one's page, unless that one failed.
    page = reserve(out, now)
    try:
        lines = fetch(since)
    except Exception as e:  # noqa: BLE001  the file must say what failed, whatever it was
        page.write_text(f"# Error reports, {window}\n\n- SSH: FAILED: {e}\n- Nothing was read; this is not a quiet night.\n")
        print(f"reports: {page} (failed: {e})", file=sys.stderr)
        return 1
    server = next((l["server"] for l in lines if "server" in l), {})
    groups = [l for l in lines if "grp" in l]
    page.write_text(render(groups, server, seen, state.get("counts", {}), window, "ok"))
    seen |= {g["grp"] for g in groups}
    seen_path.write_text(json.dumps(sorted(seen)))
    state_path.write_text(json.dumps({"since_ms": now_ms, "counts": {g["grp"]: g["count"] for g in groups}}))
    cutoff = now - dt.timedelta(days=KEEP_DAYS)
    for old in out.iterdir():
        if not PAGE.fullmatch(old.name):
            continue
        try:
            if dt.datetime.strptime(old.name[:10], "%Y-%m-%d").replace(tzinfo=dt.UTC) < cutoff:
                old.unlink()
        except ValueError:
            continue
    print(f"reports: {page}")
    return 0


def self_test() -> None:
    schema = """CREATE TABLE report (id INTEGER PRIMARY KEY, day INTEGER NOT NULL, hour INTEGER NOT NULL,
        batch INTEGER NOT NULL, app TEXT NOT NULL, version TEXT NOT NULL, kind TEXT NOT NULL, grp TEXT NOT NULL,
        count INTEGER NOT NULL, body TEXT NOT NULL)"""
    with tempfile.TemporaryDirectory() as scratch:
        root = Path(scratch)
        db = root / "reports.sqlite"
        conn = sqlite3.connect(db)
        conn.execute(schema)
        now = dt.datetime(2026, 11, 8, 3, tzinfo=dt.UTC)
        now_ms = int(now.timestamp() * 1000)
        today, h = now_ms // DAY_MS, (now_ms % DAY_MS) // HOUR_MS

        def body(message: str, channel: str = "release") -> str:
            return json.dumps(
                {"device": {"app": "android", "version": "1.0", "channel": channel}, "report": {"kind": "panic", "message": message, "where": "crates/a.rs:1"}}
            )

        rows = [
            (today, h, 1, "android", "1.0", "panic", "aaaa", 3, body("old")),
            (today, h, 2, "android", "1.0", "panic", "aaaa", 2, body("new one")),
            (today, h, 2, "android", "1.1", "panic", "bbbb", 1, body("b")),
            (today, h, 3, "android", "1.1", "core", "wwww", 1, body("walk", "walk")),
            (today - 2, 0, 4, "android", "1.0", "panic", "cccc", 9, body("too old for the window")),
        ]
        for n, (reopens, network) in enumerate([(1, "wifi"), (2, "wifi"), (0, "ethernet")]):
            play = {"device": {"app": "android", "version": "1.1", "channel": "release"},
                    "report": {"kind": "playback", "message": "m", "session": {"reopens": reopens, "network": network}}}
            rows.append((today, h, 10 + n, "android", "1.1", "playback", "pppp", 1, json.dumps(play)))
        conn.executemany("INSERT INTO report (day, hour, batch, app, version, kind, grp, count, body) VALUES (?,?,?,?,?,?,?,?,?)", rows)
        conn.commit()
        conn.close()
        got = summary(db, now_ms - DAY_MS)
        assert got[0]["server"]["rows"] == 8 and got[0]["server"]["bytes"] > 0, got[0]
        assert show(db, 2)["body"]["report"]["message"] == "new one" and show(db, 99) is None
        groups = {g["grp"]: g for g in got[1:]}
        assert set(groups) == {"aaaa", "bbbb", "wwww", "pppp"}, groups.keys()
        # Every session of a group counts, not only the newest one.
        assert groups["pppp"]["plays"] == {"sessions": 3, "stalls": 0, "reopens": 3, "recovered": 0, "moves": 0,
                                           "network": {"wifi": 2, "ethernet": 1}}, groups["pppp"]["plays"]
        assert "plays" not in groups["aaaa"]
        assert line(groups["pppp"]).endswith("{3 sessions, reopens 3, network wifi 2 ethernet 1}"), line(groups["pppp"])
        assert (groups["aaaa"]["count"], groups["aaaa"]["reports"], groups["aaaa"]["batches"]) == (5, 2, 2)
        assert groups["aaaa"]["body"]["report"]["message"] == "new one", "the newest body"
        # A first night: everything is new, walk builds apart.
        out = root / "out"
        assert nightly(lambda since: got, out, now) == 0
        page = (out / "2026-11-08.md").read_text()
        new = page.split("## New")[1].split("## More")[0]
        assert "`aaaa`" in new and "`bbbb`" in new and "`wwww`" not in new, page
        assert "`wwww`" in page.split("## Walk and debug builds")[1]
        # A playback report names its failure kind and its source's class where a panic names its code.
        playback = {"report": {"kind": "playback", "message": "dropped after 5 to 20 min played",
                               "context": {"failureKind": "timeout"}, "attempts": [{"source": "torrent", "failure": "timeout"}]}}
        text = line({"grp": "pppp", "kind": "playback", "count": 1, "batches": 1, "apps": ["android"], "versions": ["1.0"], "body": playback})
        assert "@ timeout torrent timeout" in text, text
        playback["report"]["session"] = {"reopens": 1, "recovered": 1, "network": "wifi",
                                         "chain": [{"class": "http", "outcome": "recovered", "reopens": 1}],
                                         "timeline": [{"t": 70, "e": "drop", "w": "network"}, {"t": 98, "e": "recovered"}]}
        text = line({"grp": "pppp", "kind": "playback", "count": 1, "batches": 1, "apps": ["android"], "versions": ["1.0"], "body": playback})
        assert "[reopens 1, recovered 1, network wifi, chain class http outcome recovered reopens 1]" in text, text
        assert timeline(playback["report"]["session"]) == ["+70s drop network", "+98s recovered"]
        # The next night: aaaa more than doubled, bbbb is known, nothing new.
        later = now + dt.timedelta(days=1)
        grown = [got[0], dict(groups["aaaa"], count=11), dict(groups["bbbb"])]
        assert nightly(lambda since: grown, out, later) == 0
        page = (out / "2026-11-09.md").read_text()
        assert "New groups: 0" in page
        assert "`aaaa`" in page.split("## More than doubled")[1].split("## Known")[0]
        assert "`bbbb`" in page.split("## Known")[1]
        # A failed SSH call still writes a file that says so, and fails.
        def broken(since: int) -> list[dict]:
            raise RuntimeError("ssh exited 255")

        assert nightly(broken, out, later + dt.timedelta(days=1)) == 1
        assert "FAILED" in (out / "2026-11-10.md").read_text()
        # A good run after it on the same day replaces the failed page.
        assert nightly(lambda since: grown, out, later + dt.timedelta(days=1, hours=2)) == 0
        assert "FAILED" not in (out / "2026-11-10.md").read_text()
        assert not list(out.glob("2026-11-10-*.md"))
        # An empty page (a run killed during its fetch) is replaced, not left blank beside a later page.
        (out / "2026-11-10.md").write_text("")
        assert nightly(lambda since: grown, out, later + dt.timedelta(days=1, hours=3)) == 0
        assert "Error reports" in (out / "2026-11-10.md").read_text()
        assert not list(out.glob("2026-11-10-*.md"))
        # A second run on the same day writes its own page and keeps the first.
        first = (out / "2026-11-08.md").read_text()
        assert nightly(lambda since: got, out, now + dt.timedelta(hours=5)) == 0
        assert (out / "2026-11-08.md").read_text() == first
        assert (out / "2026-11-08-080000.md").exists()
        # Two runs in one minute do not overwrite each other.
        assert nightly(lambda since: got, out, now + dt.timedelta(hours=5, seconds=7)) == 0
        assert (out / "2026-11-08-080007.md").exists()
        # Two runs in one second neither: the clash takes -2, then -3.
        for suffix in ("-2", "-3"):
            assert nightly(lambda since: got, out, now + dt.timedelta(hours=5, seconds=7)) == 0
            assert (out / f"2026-11-08-080007{suffix}.md").read_text().startswith("# Error reports"), suffix
        assert (out / "2026-11-08-080007.md").read_text() != "" and (out / "2026-11-08.md").read_text() == first
        # A name taken by another run between the look and the write is skipped, not overwritten.
        taken = out / "2026-11-20-090000.md"
        (out / "2026-11-20.md").write_text("first")
        taken.write_text("mine")
        assert nightly(lambda since: got, out, dt.datetime(2026, 11, 20, 9, 0, 0, tzinfo=dt.UTC)) == 0
        assert taken.read_text() == "mine" and (out / "2026-11-20-090000-2.md").exists()
        # Summaries past 30 days go: the script's own names only, never a note kept beside them.
        for name in ("2026-09-01.md", "2026-09-01-120000.md", "2026-09-01-notes.md", "2026-09-01-1200.md"):
            (out / name).write_text("old")
        assert nightly(lambda since: grown, out, later + dt.timedelta(days=2)) == 0
        assert not (out / "2026-09-01.md").exists() and not (out / "2026-09-01-120000.md").exists()
        assert (out / "2026-09-01-notes.md").exists() and (out / "2026-09-01-1200.md").exists()
    print("reports.py self-test: ok")


def main(argv: list[str]) -> int:
    if argv[1:] == ["--self-test"]:
        self_test()
        return 0
    if len(argv) == 3 and argv[1] == "summary":
        for entry in summary(DB, int(argv[2])):
            print(json.dumps(entry))
        return 0
    if len(argv) == 3 and argv[1] == "show" and argv[2].isdigit():
        found = show(DB, int(argv[2]))
        print(json.dumps(found, indent=1))
        return 0 if found else 1
    if argv[1:] == ["nightly"]:
        return nightly()
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
