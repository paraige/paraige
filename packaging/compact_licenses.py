#!/usr/bin/env python3
"""Turns the JSON of `cargo about generate --format json` into a compact THIRD-PARTY-LICENSES.txt.

cargo-about keeps one section per distinct license text, and the texts of two crates under the
same license often differ only by their copyright line: Apache-2.0 came out 60 times, MIT 92.
Here each license is written once, after the list of the crates under it, each with its own
copyright lines (what MIT, BSD and ISC require to keep). A text that differs from its license's
usual wording beyond the copyright lines and layout (less than 90 % alike) is kept whole, under its
crate. A crate met several times under one license (one per license file) is listed once. NOTICE files of the
crates (Apache-2.0, section 4d) are kept whole too.

    compact_licenses.py LICENSES.json OUTPUT
"""

import difflib
import json
import os
import re
import sys
from collections import Counter, defaultdict

RULE = "=" * 80

# Where the terms of each license start: the title and copyright lines above vary.
TERMS_START = {
    "MIT": "permission is hereby granted",
    "MIT-0": "permission is hereby granted",
    "ISC": "permission to use, copy, modify",
    "0BSD": "permission to use, copy, modify",
    "BSD-2-Clause": "redistribution and use",
    "BSD-3-Clause": "redistribution and use",
    "Zlib": "this software is provided",
    "Apache-2.0": "terms and conditions for use",
    "BSL-1.0": "permission is hereby granted",
}
# Where the terms end: Apache-2.0's appendix ("How to apply…") is not part of them.
TERMS_END = {"Apache-2.0": "end of terms and conditions"}

COPYRIGHT = re.compile(r"^\s*(copyright\b|\(c\)|©)", re.IGNORECASE)
# A notice names a year ("Copyright (c) 2018 …") or a sign: "(c) You must retain…" in the
# Apache-2.0 terms does not.
YEAR_OR_SIGN = re.compile(r"\b(19|20)\d{2}\b|©|^\s*copyright\s*\(c\)", re.IGNORECASE)


def is_notice(line):
    return bool(
        COPYRIGHT.match(line)
        and YEAR_OR_SIGN.search(line)
        and not TEMPLATE.search(line)
        and "notice" not in line.lower()
    )
TEMPLATE = re.compile(r"\[yyyy\]|\{yyyy\}|<year>|\[year\]|\[fullname\]", re.IGNORECASE)


def copyright_lines(text):
    lines = []
    for line in text.splitlines():
        line = line.strip()
        if is_notice(line):
            if line not in lines:
                lines.append(line)
    return lines


def words(text):
    return re.sub(r"[^a-z0-9]+", " ", text.lower()).strip()


def terms(license_id, text):
    """The license's terms, normalised to compare two texts; None when not recognised."""
    start = TERMS_START.get(license_id)
    flat = words(text)
    if start is None:
        return words("\n".join(l for l in text.splitlines() if not is_notice(l.strip())))
    begin = flat.find(words(start))
    if begin < 0:
        return None
    flat = flat[begin:]
    end = TERMS_END.get(license_id)
    if end and words(end) in flat:
        flat = flat[: flat.find(words(end))]
    return flat


def alike(key, usual_key):
    if key is None or usual_key is None:
        return False
    if key == usual_key:
        return True
    matcher = difflib.SequenceMatcher(None, key.split(), usual_key.split(), autojunk=False)
    return matcher.ratio() >= 0.9


def notice_files(manifest_path):
    folder = os.path.dirname(manifest_path)
    found = []
    for name in sorted(os.listdir(folder)):
        if name.upper().split(".")[0] in ("NOTICE", "NOTICES"):
            with open(os.path.join(folder, name), encoding="utf-8", errors="replace") as notice:
                found.append(notice.read().strip())
    return found


def main(source, output):
    data = json.load(open(source, encoding="utf-8"))
    # license id → name, and every (crate, text) under it.
    names = {}
    uses = defaultdict(list)
    for license in data["licenses"]:
        names[license["id"]] = license["name"]
        for used in license["used_by"]:
            uses[license["id"]].append((used["crate"], license["text"]))

    out = []
    out.append("Paraige — third-party licenses")
    out.append("==============================")
    out.append("")
    out.append("Paraige is released under the MIT License (LICENSE). It is built with the open")
    out.append("source components below. For each license: the components under it, with their")
    out.append("copyright notices, then the license text, which applies to each of them. Source")
    out.append("code: https://crates.io/crates/<name> or the repository given. Components under")
    out.append("the Mozilla Public License 2.0 are used unmodified; their source code is")
    out.append("available at the same places.")

    notices = []
    seen = set()
    order = sorted(uses, key=lambda id_: (-len(uses[id_]), id_))
    for license_id in order:
        entries = sorted(uses[license_id], key=lambda e: (e[0]["name"], e[0]["version"]))
        keys = [terms(license_id, text) for _, text in entries]
        usual_key = Counter(k for k in keys if k is not None).most_common(1)
        usual_key = usual_key[0][0] if usual_key else None
        usual_text = next(text for (_, text), k in zip(entries, keys) if k == usual_key)

        # Each crate once: its copyright lines, and the texts unlike the usual one.
        crates = {}
        for (crate, text), key in zip(entries, keys):
            entry = crates.setdefault(crate["id"], {"crate": crate, "lines": [], "texts": []})
            if alike(key, usual_key):
                entry["lines"] += [l for l in copyright_lines(text) if l not in entry["lines"]]
            elif text.strip() not in entry["texts"]:
                entry["texts"].append(text.strip())

        out += ["", RULE, f"{names[license_id]} ({license_id})", RULE, ""]
        for entry in crates.values():
            crate = entry["crate"]
            head = f"{crate['name']} {crate['version']}"
            if crate.get("repository"):
                head += f" — {crate['repository']}"
            out.append(head)
            lines = entry["lines"]
            if not lines and not entry["texts"] and crate.get("authors"):
                lines = ["Authors: " + ", ".join(crate["authors"])]
            out += [f"    {line}" for line in lines]
            for text in entry["texts"]:
                out.append("    License text of this component:")
                out += [f"    {line}".rstrip() for line in text.splitlines()]
            if crate["id"] not in seen:
                seen.add(crate["id"])
                for notice in notice_files(crate["manifest_path"]):
                    notices.append((head, notice))
        out += ["", f"--- {names[license_id]} ---", ""]
        out += [line for line in usual_text.strip().splitlines() if not is_notice(line.strip())]

    if notices:
        out += ["", RULE, "NOTICE files", RULE]
        for head, notice in notices:
            out += ["", head, ""] + notice.splitlines()

    with open(output, "w", encoding="utf-8") as file:
        file.write("\n".join(out).rstrip() + "\n")


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
