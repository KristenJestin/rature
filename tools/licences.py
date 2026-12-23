#!/usr/bin/env python3
"""The licences of the crates built in (docs/releases.md, "The archive"), on the standard output:
each crate with its version, its licence and the texts its sources give, a text once with the crates
it applies to. Called by tools/notice.sh --dependencies, which gives the crates on the standard
input: `<crate> v<version> ...|<licence>|<repository>`, one a line.

Everything is read from the sources cargo downloaded for Cargo.lock. What they lack is in
packaging/licences/, a file each. A crate whose licence's text is found in neither stops it, named.
"""

import html
import json
import os
import re
import struct
import subprocess
import sys
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TARGET = "x86_64-unknown-linux-gnu"

# THE CHOICE, for a crate offered under several licences: the first of these whose text its sources
# give. MIT comes first as its text carries the copyright lines. When they give none of them,
# Apache-2.0 if it is offered: its text is the same for everyone.
CHOICE = ["MIT", "Apache-2.0", "BSD-3-Clause", "BSD-2-Clause", "ISC", "Zlib"]
APACHE = ROOT / "packaging/Apache-2.0.txt"

# A licence's text is known by a sentence of its own, never by its file's name. All of them must be
# there, and none of those after "-".
KNOWN = {
    "MIT": ["permission is hereby granted, free of charge, to any person", "this permission notice"],
    "MIT-0": ["permission is hereby granted, free of charge, to any person", "-this permission notice"],
    "Apache-2.0": ["apache license", "version 2.0, january 2004", "terms and conditions for use, reproduction"],
    "LLVM-exception": ["as an exception, if, as a result of your compiling your source code"],
    "BSD-3-Clause": ["redistribution and use in source and binary forms", "endorse or promote products"],
    "BSD-2-Clause": ["redistribution and use in source and binary forms", "-endorse or promote products"],
    "ISC": ["distribute this software for any purpose", "and this permission notice appear in all copies"],
    "0BSD": ["distribute this software for any purpose", "-and this permission notice appear in all copies"],
    "Zlib": ["altered source versions must be plainly marked"],
    "BSL-1.0": ["boost software license - version 1.0"],
    "Unlicense": ["this is free and unencumbered software released into the public domain"],
    "CC0-1.0": ["cc0 1.0 universal", "statement of purpose"],
    "Unicode-3.0": ["unicode license v3", "permission is hereby granted, free of charge"],
    "CDLA-Permissive-2.0": ["community data license agreement", "permissive", "version 2.0"],
    "MPL-2.0": ["mozilla public license", "1.1. \"contributor\""],
    "OFL-1.1": ["sil open font license version 1.1", "permission & conditions"],
    "GPL-2.0-only": ["gnu general public license version 2, june 1991", "terms and conditions for copying"],
    "AGPL-3.0-only": ["gnu affero general public license", "13. remote network interaction"],
}

# The files that hold a licence or a notice, by name; and the source files named after one.
NAMED = re.compile(r"licen[cs]e|copying|copyright|notice|third.?party|^(ofl|ftl)\b", re.I)
SOURCE = re.compile(r"\.(rs|c|cc|cpp|h|hpp|js|ts|py|sh|html|svg|png|json|toml|ya?ml|xml)$", re.I)
# The folders of a crate that nothing is built in from.
ASIDE = re.compile(
    r"^(\.git|\.github|target|.*[-_]?tests?|testing|testdata|examples?|samples?|bench(es)?|perf|fuzz.*|ci"
    r"|scripts?|tools?|builds?|contrib|(vendored_)?python|node_modules)$",
    re.I,
)


def fail(message):
    sys.exit(f"licences.py: {message}")


def flat(text):
    """The text as compared: its words alone, without how its lines are broken, commented or quoted."""
    text = text.replace("“", '"').replace("”", '"')
    return " ".join(re.sub(r"(?m)^[ \t]*(//+|#+|\*+)(?=\s)", "", text).split()).lower()


def licences_in(text):
    words = flat(text)
    return {
        name
        for name, signs in KNOWN.items()
        if all((s[1:] not in words) if s[0] == "-" else (s in words) for s in signs)
    }


def parsed(expression):
    """An SPDX expression as nested ("AND"|"OR", [parts]), or a licence's name. `/` is an old OR."""
    tokens = re.findall(r"[()]|[^\s()]+", expression.replace("/", " OR "))

    def either():
        parts = [both()]
        while tokens and tokens[0] == "OR":
            tokens.pop(0)
            parts.append(both())
        return parts[0] if len(parts) == 1 else ("OR", parts)

    def both():
        parts = [one()]
        while tokens and tokens[0] == "AND":
            tokens.pop(0)
            parts.append(one())
        return parts[0] if len(parts) == 1 else ("AND", parts)

    def one():
        if not tokens:
            fail(f"the licence {expression!r} is cut short")
        token = tokens.pop(0)
        if token == "(":
            inner = either()
            if not tokens or tokens.pop(0) != ")":
                fail(f"the licence {expression!r} is cut short")
            return inner
        if tokens and tokens[0] == "WITH":
            tokens.pop(0)
            return ("AND", [token, tokens.pop(0)])
        return token

    tree = either()
    if tokens:
        fail(f"the licence {expression!r} is not understood")
    return tree


def every(tree):
    return {tree} if isinstance(tree, str) else set().union(*map(every, tree[1]))


def taken(tree, given):
    """The licences a crate is taken under, of those its expression offers, `given` the ones whose
    text is at hand."""
    if isinstance(tree, str):
        return {tree}
    parts = [taken(part, given) for part in tree[1]]
    if tree[0] == "AND":
        return set().union(*parts)

    def rank(part):
        missing = part - given
        known = [CHOICE.index(name) if name in CHOICE else len(CHOICE) for name in part]
        return (0 if not missing else 1 if missing == {"Apache-2.0"} else 2, max(known), sorted(part))

    return min(parts, key=rank)


def read(path):
    data = path.read_bytes()
    try:
        return data.decode("utf-8-sig")
    except UnicodeDecodeError:
        return data.decode("latin-1")


def files_of(folder):
    """The licence and notice files of a crate, the code it carries from elsewhere included, each
    as its path in the crate."""
    for where, folders, files in os.walk(folder):
        folders[:] = sorted(f for f in folders if not ASIDE.match(f))
        inside = Path(where).relative_to(folder)
        # `license/MIT`, `.licenses/Someone-Apache`: the folder says what the files are.
        told = re.fullmatch(r"\.?licen[cs]es?", inside.name, re.I)
        for name in sorted(files):
            if (told or NAMED.search(name)) and not SOURCE.search(name):
                yield inside / name


def without_refused(texts, refused):
    """The texts, less those of the licences not taken, and less the GPL's where a component carried
    offers another licence beside it, in the same folder. A text not known is kept."""
    beside = {}
    for path, text in texts:
        beside.setdefault(os.path.dirname(path), set()).update(licences_in(text) - {"GPL-2.0-only"})
    for path, text in texts:
        found = licences_in(text)
        if found and found <= refused:
            continue
        if found == {"GPL-2.0-only"} and beside[os.path.dirname(path)]:
            continue
        yield path, text


def syntaxes(folder):
    """The licences of the syntaxes two-face carries, which it keeps as syntect dumps them (zlib,
    then bincode: a count, then for each its kind, its text and its path)."""
    data = zlib.decompress((folder / "generated/acknowledgements_full.bin").read_bytes())
    at = 0

    def number(form):
        nonlocal at
        (value,) = struct.unpack_from(form, data, at)
        at += struct.calcsize(form)
        return value

    def string():
        nonlocal at
        size = number("<Q")
        value = data[at : at + size]
        if len(value) != size:
            raise ValueError("a text is cut short")
        at += size
        return value.decode()

    def listed():
        found = []
        for _ in range(number("<Q")):
            number("<I")
            text, path = string(), string()
            found.append((path, text))
        return found

    try:
        # The themes' come next: Rature shows none of them. Read all the same, to be sure that the
        # form is the one expected.
        of_syntaxes, _ = listed(), listed()
        if at != len(data) or not of_syntaxes:
            raise ValueError("more, or less, than expected")
    except (ValueError, struct.error) as error:
        fail(f"two-face's acknowledgements are not in the form expected: {error}")
    return of_syntaxes


def standard_library():
    """Rust's own library, built in without being a crate of Cargo.lock: the notice the toolchain
    ships, a page."""
    rustc = os.environ.get("RUSTC", "rustc")
    ask = lambda *what: subprocess.run(
        [rustc, *what], cwd=ROOT, check=True, capture_output=True, text=True
    ).stdout.strip()
    sysroot = Path(ask("--print", "sysroot"))
    places = [
        sysroot / "share/doc/rust/COPYRIGHT-library.html",
        # Arch Linux's package, for a local run.
        sysroot / "share/licenses/rust/COPYRIGHT-library.html.rustc",
    ]
    page = next((place for place in places if place.is_file()), None)
    if page is None:
        fail(f"the notice of Rust's standard library is not at {places[0]}")
    plain = lambda markup: html.unescape(re.sub(r"<[^>]+>", "", markup))
    head, *crates = read(page).split("<h3>")
    head = re.sub(r"(?s)^.*?(?=<h2 id=\"short-version\")", "", head)
    texts = [("COPYRIGHT-library.html", re.sub(r"\s*\n\s*\n\s*", "\n\n", plain(head)))]
    for crate in crates:
        name = plain(crate.split("</h3>")[0]).lstrip("📦 ")
        licence = re.search(r"<b>License:</b>([^<]*)</p>", crate)
        shipped = [
            (f"{name}/{plain(file)}", plain(text))
            for file, text in re.findall(r"(?s)<summary>(.*?)</summary>\s*<pre>(.*?)</pre>", crate)
        ]
        if not licence:
            fail(f"the notice of Rust's standard library names no licence for {name}")
        tree = parsed(plain(licence[1]))
        given = set().union(*(licences_in(text) for _, text in shipped))
        texts += without_refused(shipped, every(tree) - taken(tree, given))
    texts.append(("LICENSE-APACHE", read(APACHE)))
    return ask("--version").split()[1], texts


def exceptions():
    """packaging/licences/*.txt: `for:` (a repository, or a crate's name), `source:` (an address),
    maybe `note:`, an empty line, then the text."""
    found = []
    for path in sorted((ROOT / "packaging/licences").glob("*.txt")):
        head, _, text = read(path).partition("\n\n")
        fields = dict(line.split(": ", 1) for line in head.splitlines() if ": " in line)
        if not {"for", "source"} <= fields.keys() or not text.strip():
            fail(f"{path} lacks its for:, its source: or its text")
        found.append({"path": path, "used": False, "text": text, **fields})
    return found


def address(repository):
    return repository.rstrip("/").removesuffix(".git").rstrip("/").lower()


def main():
    version = sys.argv[1]
    crates = [line.rstrip("\n").split("|") for line in sys.stdin if line.strip()]
    metadata = subprocess.run(
        [os.environ.get("CARGO", "cargo"), "metadata", "--manifest-path", ROOT / "Cargo.toml"]
        + ["--format-version", "1", "--locked", "--filter-platform", TARGET],
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    packages = {(p["name"], p["version"]): p for p in json.loads(metadata)["packages"]}
    added = exceptions()

    texts = {}  # as compared: [its number, the text, the crates it applies to]
    components, missing = [], []

    def numbers(owner, owned):
        found = set()
        for path, text in owned:
            if not text.strip():
                continue
            entry = texts.setdefault(flat(text), [len(texts) + 1, text, []])
            if (owner, path) not in entry[2]:
                entry[2].append((owner, path))
            found.add(entry[0])
        return ", ".join(map(str, sorted(found)))

    for crate, licence, repository in crates:
        name, number = crate.split()[:2]
        number = number.removeprefix("v")
        package = packages[name, number]
        folder = Path(package["manifest_path"]).parent
        if folder == ROOT:
            continue
        shipped = [(str(path), read(folder / path)) for path in files_of(folder)]
        own = package["license_file"]
        if own and own not in dict(shipped) and (folder / own).is_file():
            shipped.append((own, read(folder / own)))
        for entry in added:
            if entry["for"] == name or address(entry["for"]) == address(repository):
                entry["used"] = True
                note = f"\n({entry['note']})" if "note" in entry else ""
                shipped.append((f"{entry['source']}{note}", entry["text"]))
        if name == "two-face":
            shipped += syntaxes(folder)

        tree = parsed(licence)
        # The MPL's is LICENSE-third-party.txt's to give.
        given = {"MPL-2.0"}.union(*(licences_in(text) for _, text in shipped))
        under = taken(tree, given)
        lacking = under - given
        if lacking == {"Apache-2.0"}:
            shipped.append(("no text in its sources, the licence's own", read(APACHE)))
        elif lacking:
            missing.append(f"{name} {number} ({licence}): no text of {', '.join(sorted(lacking))}")
            continue
        kept = without_refused(shipped, (every(tree) - under) | {"MPL-2.0"})
        lines = [f"{name} {number} ({licence})"]
        if under != every(tree):
            lines.append(f"  taken under: {' AND '.join(sorted(under))}")
        if "MPL-2.0" in under:
            lines.append("  MPL-2.0: its source and the text are in LICENSE-third-party.txt")
        listed = numbers(f"{name} {number}", kept)
        if listed:
            lines.append(f"  texts: {listed}")
        components.append("\n".join(lines))

    if missing:
        fail(
            "these crates give no text of their licence. Add it, from their repository, to "
            "packaging/licences/ (docs/releases.md, \"The archive\"):\n  " + "\n  ".join(missing)
        )
    unused = [str(entry["path"].relative_to(ROOT)) for entry in added if not entry["used"]]
    if unused:
        fail(f"no crate built in needs these any more, remove them: {', '.join(unused)}")

    rust, owned = standard_library()
    library = numbers(f"Rust's standard library {rust}", owned)

    print(f"""LICENCES OF THE DEPENDENCIES: RATURE {version}

Rature is under the GNU Affero General Public License, version 3 only (LICENSE). Its binary also
holds the components below, each under its own licence. Those under the Mozilla Public License, Servo
first of all, are in LICENSE-third-party.txt with the address of their source; the fonts of the
window are in LICENSE-fonts.txt.

Each component is followed by the numbers of its texts, which are given once each in the second part
of this file, with the components they apply to. Where a component is offered under several licences,
"taken under" says which one Rature takes. A component's texts include those of the code it carries
from elsewhere, whether or not this build compiles that code.

Portions of this software are copyright (c) The FreeType Project (www.freetype.org). All rights
reserved.

COMPONENTS

Rust's standard library {rust} (MIT OR Apache-2.0)
  taken under: Apache-2.0
  texts: {library}""")
    print("\n".join(components))
    print("\nTEXTS")
    for number, text, owners in texts.values():
        print(f"\n{'=' * 100}\n[{number}]")
        paths = {}
        for owner, path in owners:
            paths.setdefault(path, []).append(owner)
        for path, of in paths.items():
            print(f"{', '.join(of)}: {path}")
        lines = [line.rstrip() for line in text.replace("\r\n", "\n").replace("\f", "\n").split("\n")]
        print(f"{'-' * 100}\n" + "\n".join(lines).strip("\n"))


main()
