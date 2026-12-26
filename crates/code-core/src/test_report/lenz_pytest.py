"""Lenz's part of a pytest run, loaded through PYTEST_PLUGINS.

It writes a line of JSON for each test that begins and each that ends to the file LENZ_TEST_REPORT names, as Lenz's Ruby
reporter does (`test_report.rs` reads them), and does nothing without that name. It never changes what the run prints or how
it ends: an error of its own is kept to itself, and a report that cannot be written is given up. Python 3.8, pytest 7.0.
"""

import io
import json
import os
import pprint
import re
import sys
import traceback
from contextlib import suppress

import pytest

# A longer value is not kept: nobody reads it, and it would wait for its text.
LIMIT = 1 << 20
MESSAGE = 64 << 10
FRAMES = 50
COLOURS = re.compile(r"\x1b\[[0-9;]*m")
# From the one a test keeps when its phases differ to the one that says the most.
WORST = ["passed", "skipped", "pending", "failed", "error"]


@pytest.hookimpl(tryfirst=True)
def pytest_load_initial_conftests(early_config, args):
    """Debugged, tests run in this process, and are measured by nothing else that follows each line."""
    if not os.environ.get("LENZ_TEST_DEBUG"):
        return
    with suppress(Exception):
        if early_config.pluginmanager.hasplugin("xdist"):
            args.insert(args.index("--") if "--" in args else len(args), "-n0")
        # pytest-cov reads its options before it is asked for anything.
        if hasattr(early_config.known_args_namespace, "cov_source"):
            early_config.known_args_namespace.cov_source = []


def pytest_configure(config):
    # A test may run pytest itself, which has no part in this report: only the first finds the name.
    path = os.environ.pop("LENZ_TEST_REPORT", None)
    worker = hasattr(config, "workerinput")
    if path or worker:
        with suppress(Exception):
            config.pluginmanager.register(Details(config), "lenz-details")
    if path and not worker:
        with suppress(Exception):
            config.pluginmanager.register(Results(config, path), "lenz-results")


class Details:
    """What is known only where a test runs, which may be a worker of xdist's: it goes with the report as `lenz`."""

    def __init__(self, config):
        self.root = str(config.rootpath)
        self.folder = str(config.invocation_params.dir)
        self.compared = None
        self.lines = {}
        # A Python kept inside the project is not the project's own code.
        self.python = tuple(p + os.sep for p in (sys.prefix, sys.base_prefix) if p.startswith((self.root + os.sep, self.folder + os.sep)))

    def pytest_assertrepr_compare(self, op, left, right):
        with suppress(Exception):
            frame = sys._getframe(1)
            while frame and frame.f_globals.get("__name__", "").split(".")[0] in ("_pytest", "pluggy"):
                frame = frame.f_back
            self.compared = (frame.f_code, frame.f_lineno, values(right, left)) if frame and op == "==" else None

    @pytest.hookimpl(hookwrapper=True)
    def pytest_runtest_makereport(self, item, call):
        outcome = yield
        with suppress(Exception):
            report, more = outcome.get_result(), {}
            line = self.own_line(item)
            if line:
                more["line"] = line
            if call.excinfo and report.failed:
                stack = list(traceback.walk_tb(call.excinfo.tb))
                more["backtrace"] = self.frames(stack)
                found = self.compared_in(stack)
                if found:
                    more["expected"], more["actual"] = found
            if more:
                report.lenz = more
        self.compared = None

    @pytest.hookimpl(hookwrapper=True)
    def pytest_make_collect_report(self, collector):
        outcome = yield
        with suppress(Exception):
            report = outcome.get_result()
            if report.failed:
                error = report.call.excinfo.value
                # pytest's own words for a file it cannot import, over the reason.
                if isinstance(error, pytest.Collector.CollectError):
                    error = error.__cause__ or error
                stack = list(traceback.walk_tb(error.__traceback__))
                file = str(collector.path)
                line = error.lineno if isinstance(error, SyntaxError) and error.filename == file else None
                line = line or next((n for frame, n in reversed(stack) if frame.f_code.co_filename == file), 1)
                message = "".join(traceback.format_exception_only(type(error), error)).strip().splitlines()[-1]
                report.lenz = {"line": line, "message": message, "backtrace": self.frames(stack)}

    def own_line(self, item):
        """The line in the file `item` is named by, where that is not the file it is written in."""
        file = os.path.join(self.root, *item.nodeid.split("::")[0].split("/"))
        if os.path.normpath(os.path.join(self.root, item.location[0])) == os.path.normpath(file):
            return None
        held = item.getparent(pytest.Class)
        if held is None:
            return 1
        if held.nodeid not in self.lines:
            self.lines[held.nodeid] = (held.reportinfo()[1] or 0) + 1
        return self.lines[held.nodeid]

    def frames(self, stack):
        """The project's own of `stack`, the innermost first."""
        found = []
        for frame, line in reversed(stack):
            file = frame.f_code.co_filename
            inside = file.startswith((self.root + os.sep, self.folder + os.sep)) and not (self.python and file.startswith(self.python))
            if inside and "site-packages" not in file.split(os.sep) and len(found) < FRAMES:
                found.append({"file": os.path.relpath(file, self.folder), "line": line, "label": frame.f_code.co_name})
        return found

    def compared_in(self, stack):
        """The values, expected and actual, whose difference is what failed in `stack`."""
        frame, line = stack[-1]
        if self.compared and self.compared[:2] == (frame.f_code, line):
            return self.compared[2]
        for frame, _ in stack:
            name, held = frame.f_code.co_name, frame.f_locals
            if frame.f_globals.get("__name__") == "unittest.case" and name.startswith("assert") and "Not" not in name and "first" in held and "second" in held:
                return values(held["second"], held["first"])
        return None


class Results:
    """Writes the report, in the process that prints the run."""

    def __init__(self, config, path):
        self.root = str(config.rootpath)
        self.folder = str(config.invocation_params.dir)
        self.out = open(path, "ab")
        self.tests = {}
        # Those of them with a failed subtest.
        self.parted = set()
        self.examples = self.failures = 0
        self.unread = set()
        self.write("start", framework="pytest")

    def write(self, event, **more):
        if self.out is None:
            return
        try:
            self.out.write(json.dumps(dict(more, event=event), ensure_ascii=False).encode("utf-8", "replace") + b"\n")
            self.out.flush()
        except Exception:
            self.out = None

    def place(self, nodeid, location):
        """The file and the name in it that `nodeid` says, and the line of `location` where it is in that file."""
        file, _, name = nodeid.partition("::")
        file = os.path.normpath(os.path.join(self.root, *file.split("/")))
        here = location and os.path.normpath(os.path.join(self.root, location[0])) == file
        return {"file": os.path.relpath(file, self.folder), "name": name or nodeid, "line": (location[1] or 0) + 1 if here else 1}

    def pytest_runtest_logstart(self, nodeid, location):
        with suppress(Exception):
            self.tests.pop(nodeid, None)
            self.write("begin", **self.place(nodeid, location))

    def pytest_runtest_logreport(self, report):
        with suppress(Exception):
            # One that is run again has its last result only.
            if report.when == "setup":
                self.tests.pop(report.nodeid, None)
            test = self.tests.setdefault(report.nodeid, dict(self.place(report.nodeid, report.location), status="passed", duration=0.0))
            details = getattr(report, "lenz", {})
            status, message = said(report)
            context = getattr(report, "context", None)
            if context is not None:
                # A part of a test counts only when it fails.
                if status != "failed":
                    return
                message = "%s: %s" % (part(context), message)
                self.parted.add(report.nodeid)
            else:
                test["duration"] += report.duration
                # Its parts have said more than how many of them failed.
                if report.nodeid in self.parted and not details:
                    message = None
            test["line"] = details.get("line", test["line"])
            if WORST.index(status) > WORST.index(test["status"]):
                test["status"] = status
            if message:
                test["message"] = "\n".join(filter(None, [test.get("message"), message]))[:MESSAGE]
            if "backtrace" in details:
                test.setdefault("backtrace", details["backtrace"])
            if "expected" in details and "kind" not in test:
                test.update(kind="text", expected=details["expected"], actual=details["actual"])
            # What xdist says of a test whose worker ended has no end of its own.
            if report.when not in ("setup", "call", "teardown"):
                self.over(report.nodeid)

    def pytest_runtest_logfinish(self, nodeid):
        with suppress(Exception):
            self.over(nodeid)

    def over(self, nodeid):
        test = self.tests.pop(nodeid, None)
        self.parted.discard(nodeid)
        if test:
            self.examples += 1
            self.failures += test["status"] in ("failed", "error")
            self.write("example", **test)

    def pytest_collectreport(self, report):
        with suppress(Exception):
            # Each worker reads every file.
            if report.failed and report.nodeid not in self.unread:
                self.unread.add(report.nodeid)
                place, details = self.place(report.nodeid, None), getattr(report, "lenz", {})
                self.examples += 1
                self.failures += 1
                self.write("example", file=place["file"], name=report.nodeid + ": cannot be imported", line=details.get("line", 1), status="error", extent="package",
                           message=details.get("message") or plain(str(report.longrepr)), backtrace=details.get("backtrace", []))

    def pytest_sessionfinish(self):
        self.write("finish", examples=self.examples, failures=self.failures)

    def pytest_unconfigure(self):
        with suppress(Exception):
            self.out.close()
        self.out = None


def said(report):
    """How `report`'s phase went, and why."""
    why = report.longrepr
    if hasattr(report, "wasxfail"):
        return ("pending" if report.skipped else "passed"), re.sub("^reason: ", "", report.wasxfail or "")
    if report.skipped:
        why = why[2] if isinstance(why, tuple) else str(why or "")
        return "skipped", re.sub("^Skipped: ", "", why)
    if not report.failed:
        return "passed", None
    crash = getattr(why, "reprcrash", None)
    return ("error" if report.when in ("setup", "teardown") else "failed"), plain(crash.message if crash else str(why or ""))


def part(context):
    """A subtest as pytest calls it."""
    given = ", ".join("%s=%s" % pair for pair in context.kwargs.items())
    return " ".join(filter(None, [context.msg is not None and "[%s]" % context.msg, given and "(%s)" % given])) or "(<subtest>)"


def plain(message):
    return COLOURS.sub("", message)[:MESSAGE]


class Limited(io.StringIO):
    def write(self, text):
        if self.tell() + len(text) > LIMIT:
            raise OverflowError
        return super().write(text)


def values(expected, actual):
    """The texts of two values; `None` where they show no difference or cannot be shown."""
    try:
        texts = [v if type(v) is str else pretty(v) for v in (expected, actual)]
        if texts[0] == texts[1]:
            texts = [pretty(expected), pretty(actual)]
    except (KeyboardInterrupt, SystemExit):
        raise
    except BaseException:
        return None
    # A lone surrogate has no place in UTF-8, nor on the way from a worker.
    return [t.encode("utf-8", "replace").decode() for t in texts] if texts[0] != texts[1] and max(map(len, texts)) <= LIMIT else None


def pretty(value):
    out = Limited()
    pprint.PrettyPrinter(stream=out).pprint(value)
    return out.getvalue()[:-1]
