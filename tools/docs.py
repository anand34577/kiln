"""Build the Kiln documentation site and Wiki pages from the Markdown guides.

The same sources feed three things, so they cannot drift apart:

- a static site in ``target/docs/site`` for GitHub Pages, with a search index,
- Wiki pages in ``target/docs/wiki`` that mirror the site,
- a link and image check that fails the build on a broken reference.

Usage:
    python tools/docs.py --check     # write nothing, fail on a broken link
    python tools/docs.py             # build the site and the Wiki pages
    python tools/docs.py --serve     # build, then preview on http://localhost:8000
"""
import argparse
import shutil
import html
import json
import re
from pathlib import Path
from urllib.parse import urlsplit
import sys

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "target" / "docs"

# Order matters: it is the navigation order of the site and the Wiki.
PAGES = [
    ("index", "First sketch", ROOT / "docs/wiki/Home.md", "Home"),
    ("install", "Getting started", ROOT / "docs/wiki/Getting-Started.md", "Getting-Started"),
    ("esp32", "ESP32 boards", ROOT / "docs/wiki/ESP32.md", "ESP32"),
    ("boards", "Boards and cores", ROOT / "docs/wiki/Boards-and-Cores.md", "Boards-and-Cores"),
    ("libraries", "Libraries", ROOT / "docs/wiki/Libraries.md", "Libraries"),
    ("build", "Build and upload", ROOT / "docs/wiki/Building-and-Uploading.md", "Building-and-Uploading"),
    ("debug", "Debugging", ROOT / "docs/wiki/Debugging.md", "Debugging"),
    ("measure", "Memory and serial", ROOT / "docs/wiki/Memory-Serial-and-Plot.md", "Memory-Serial-and-Plot"),
    ("workbench", "Device workflows", ROOT / "docs" / "WORKBENCH.md", "Device-workflows"),
    ("help", "Troubleshooting", ROOT / "docs/wiki/Troubleshooting.md", "Troubleshooting"),
    ("changes", "Changelog", ROOT / "docs/wiki/Changelog.md", "Changelog"),
    ("quick-start", "Quick start", ROOT / "docs" / "quick-start.md", "Quick-start"),
    ("mcp", "MCP and agents", ROOT / "docs" / "mcp.md", "MCP-and-agents"),
    ("plugins", "Plugins", ROOT / "docs" / "plugins.md", "Plugins"),
    ("architecture", "Architecture", ROOT / "docs" / "ARCHITECTURE.md", "Architecture"),
    ("decisions", "Technical decisions", ROOT / "docs" / "TECHNICAL_DECISIONS.md", "Technical-decisions"),
    ("ui", "Interface guidelines", ROOT / "docs" / "UI_UX_GUIDELINES.md", "Interface-guidelines"),
    ("releasing", "Releasing and updates", ROOT / "docs" / "releasing.md", "Releasing-and-updates"),
    ("third-party", "Third-party inventory", ROOT / "docs" / "THIRD-PARTY.md", "Third-party-inventory"),
    ("developing", "Developing Kiln", ROOT / "docs" / "DEVELOPING.md", "Developing-Kiln"),
    ("roadmap", "Roadmap", ROOT / "docs" / "FEATURE_ROADMAP.md", "Roadmap"),
]

TITLE = "Kiln documentation"


def slug(text):
    """A stable anchor for a heading, with duplicates numbered like GitHub."""
    text = re.sub(r"`", "", text)
    text = re.sub(r"[^\w\- ]", "", text, flags=re.UNICODE).strip().lower()
    return re.sub(r"\s+", "-", text)


class Slugs:
    """Anchors per page, so duplicate headings stay linkable."""

    def __init__(self):
        self.seen = {}

    def take(self, text):
        base = slug(text) or "section"
        count = self.seen.get(base, 0)
        self.seen[base] = count + 1
        return base if count == 0 else f"{base}-{count}"


def page_for(source):
    """The site page a Markdown file is published as."""
    resolved = Path(source).resolve()
    for name, _, path, _ in PAGES:
        if path.resolve() == resolved:
            return name
    return None


def destination_for(source, path):
    if source.parent == ROOT / "docs/wiki":
        for _, _, candidate, wiki_name in PAGES:
            if wiki_name == path:
                return candidate
    return (source.parent / path).resolve()


def rewrite_link(target, from_source, for_wiki):
    """Point a relative Markdown link at its published form."""
    scheme = urlsplit(target).scheme
    if scheme and scheme not in ("https", "http", "mailto"):
        return "#"
    if scheme or target.startswith("#"):
        return target
    path, _, anchor = target.partition("#")
    if not path:
        return target
    dest = destination_for(Path(from_source), path)
    if dest.parent == ROOT / "assets/screenshots":
        if for_wiki:
            return "https://raw.githubusercontent.com/anand34577/kiln/main/assets/screenshots/" + dest.name
        return dest.name
    page = page_for(dest)
    if page is None:
        if dest.is_relative_to(ROOT):
            return "https://github.com/anand34577/kiln/blob/main/" + dest.relative_to(ROOT).as_posix() + (f"#{anchor}" if anchor else "")
        return target
    if for_wiki:
        name = next(entry[3] for entry in PAGES if entry[0] == page)
        return name + (f"#{anchor}" if anchor else "")
    return page + ".html" + (f"#{anchor}" if anchor else "")


INLINE = [
    (re.compile(r"`([^`]+)`"), lambda m: f"<code>{html.escape(m.group(1))}</code>"),
    (re.compile(r"\*\*([^*]+)\*\*"), lambda m: f"<strong>{html.escape(m.group(1))}</strong>"),
]


def inline(text, from_source, for_wiki):
    """Inline Markdown, with everything else escaped."""
    held = []

    def keep(chunk):
        held.append(chunk)
        return f"\x00{len(held) - 1}\x00"

    for pattern, replace in INLINE:
        text = pattern.sub(lambda m: keep(replace(m)), text)

    def link(match):
        image, label, target = match.groups()
        href = html.escape(rewrite_link(target, from_source, for_wiki), quote=True)
        if image:
            return keep(f'<img src="{href}" alt="{html.escape(label)}" loading="lazy">')
        return keep(f'<a href="{href}">{html.escape(label)}</a>')

    text = re.sub(r"(!?)\[([^\]]+)\]\(([^)]+)\)", link, text)
    text = html.escape(text, quote=False)
    for i in reversed(range(len(held))):
        text = text.replace(f"\x00{i}\x00", held[i])
    return text


def cells(row):
    row = row.strip()
    if row.startswith("|"):
        row = row[1:]
    if row.endswith("|"):
        row = row[:-1]
    return [cell.strip() for cell in row.split("|")]


def render(markdown, from_source, for_wiki=False):
    """Markdown to HTML for the subset the guides use."""
    lines = markdown.replace("\r\n", "\n").split("\n")
    out, headings = [], []
    slugs = Slugs()
    index = 0
    while index < len(lines):
        line = lines[index]
        fence = re.match(r"^(```+)(.*)$", line)
        if fence:
            language = fence.group(2).strip()
            index += 1
            block = []
            while index < len(lines) and not lines[index].startswith(fence.group(1)):
                block.append(lines[index])
                index += 1
            index += 1
            code = html.escape("\n".join(block))
            attribute = f' class="language-{html.escape(language)}"' if language else ""
            out.append(f"<pre><code{attribute}>{code}</code></pre>")
            continue
        heading = re.match(r"^(#{1,6})\s+(.*)$", line)
        if heading:
            level = len(heading.group(1))
            text = heading.group(2).strip()
            anchor = slugs.take(text)
            headings.append({"level": level, "text": plain(text), "id": anchor})
            out.append(
                f'<h{level} id="{anchor}">{inline(text, from_source, for_wiki)}'
                f'<a class="anchor" href="#{anchor}" aria-label="Link to this section">#</a>'
                f"</h{level}>"
            )
            index += 1
            continue
        if line.startswith("|") and index + 1 < len(lines) and re.match(r"^\|[\s:|-]+\|?$", lines[index + 1]):
            header = cells(line)
            index += 2
            body = []
            while index < len(lines) and lines[index].startswith("|"):
                body.append(cells(lines[index]))
                index += 1
            out.append("<table><thead><tr>")
            out.extend(f"<th>{inline(c, from_source, for_wiki)}</th>" for c in header)
            out.append("</tr></thead><tbody>")
            for row in body:
                out.append("<tr>")
                out.extend(f"<td>{inline(c, from_source, for_wiki)}</td>" for c in row)
                out.append("</tr>")
            out.append("</tbody></table>")
            continue
        item = re.match(r"^(\s*)([-*]|\d+\.)\s+(.*)$", line)
        if item:
            ordered = item.group(2)[0].isdigit()
            tag = "ol" if ordered else "ul"
            stack = [len(item.group(1))]
            out.append(f"<{tag}>")
            while index < len(lines):
                current = re.match(r"^(\s*)([-*]|\d+\.)\s+(.*)$", lines[index])
                if not current:
                    # A blank line inside a list keeps the list open.
                    if lines[index].strip() == "" and index + 1 < len(lines) and re.match(
                        r"^\s*([-*]|\d+\.)\s+", lines[index + 1]
                    ):
                        index += 1
                        continue
                    break
                depth = len(current.group(1))
                parts = [current.group(3)]
                while index + 1 < len(lines) and re.match(r"^\s+\S", lines[index + 1]) and not re.match(r"^\s+([-*]|\d+\.)\s", lines[index + 1]):
                    index += 1
                    parts.append(lines[index].strip())
                content = inline(" ".join(parts), from_source, for_wiki)
                if depth > stack[-1]:
                    stack.append(depth)
                    out.append(f"<{tag}>")
                while depth < stack[-1] and len(stack) > 1:
                    stack.pop()
                    out.append(f"</{tag}>")
                out.append(f"<li>{content}</li>")
                index += 1
            while len(stack) > 1:
                stack.pop()
                out.append(f"</{tag}>")
            out.append(f"</{tag}>")
            continue
        if re.match(r"^(-{3,}|\*{3,})$", line.strip()):
            out.append("<hr>")
            index += 1
            continue
        if not line.strip():
            index += 1
            continue
        paragraph = []
        while index < len(lines) and lines[index].strip() and not re.match(
            r"^(#{1,6}\s|```|\||\s*([-*]|\d+\.)\s|(-{3,}|\*{3,})$)", lines[index]
        ):
            paragraph.append(lines[index].strip())
            index += 1
        out.append(f"<p>{inline(' '.join(paragraph), from_source, for_wiki)}</p>")
    return "\n".join(out), headings


def plain(text):
    """Markdown text without its markers, for titles and the search index."""
    text = re.sub(r"`([^`]+)`", r"\1", text)
    text = re.sub(r"\*\*([^*]+)\*\*", r"\1", text)
    return re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", text).strip()


def links(markdown):
    """Targets of every Markdown link and image in a file."""
    return re.findall(r"!?\[[^\]]*\]\(([^)]+)\)", markdown)


def anchors(markdown):
    slugs = Slugs()
    return {
        slugs.take(match.group(2).strip())
        for match in re.finditer(r"^(#{1,6})\s+(.*)$", markdown, re.M)
    }


# Files that name the current version, and how they write it.
VERSIONED = ["README.md", "SECURITY.md", "docs/quick-start.md", "docs/releasing.md",
             "docs/wiki/Getting-Started.md"]
VERSION = re.compile(r"kiln-(\d+\.\d+\.\d+)-|\bKiln (\d+\.\d+(?:\.\d+)?)|"
                     r"version-(\d+\.\d+\.\d+)|\| (\d+\.\d+)\.x \| Yes")


def old_versions(text, current):
    """The versions a guide names that are not the one in Cargo.toml."""
    named = (next(filter(None, found)) for found in VERSION.findall(text))
    return [version for version in named if not f"{current}.".startswith(f"{version}.")]


def current_version():
    manifest = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    return re.search(r'(?m)^version = "([^"]+)"', manifest).group(1)


def check(pages=PAGES, verbose=True):
    """Report broken links, images and anchors. Returns the problems found."""
    problems = []
    for name, title, path, _ in pages:
        if not path.is_file():
            problems.append(f"{name}: missing source {shown(path)}")
            continue
        text = path.read_text(encoding="utf-8")
        for target in links(text):
            parts = urlsplit(target)
            if parts.scheme:
                continue
            destination = destination_for(path, parts.path) if parts.path else path
            if not destination.exists():
                problems.append(f"{shown(path)}: {target} does not exist")
                continue
            if parts.fragment and destination.suffix == ".md":
                known = anchors(destination.read_text(encoding="utf-8"))
                if slug(parts.fragment) not in known:
                    problems.append(
                        f"{shown(path)}: no heading #{parts.fragment} in {shown(destination)}"
                    )
    current = current_version()
    for name in VERSIONED:
        text = (ROOT / name).read_text(encoding="utf-8")
        for version in old_versions(text, current):
            problems.append(f"{name}: names version {version}, but this is {current}")
    if verbose:
        for problem in problems:
            print(f"broken: {problem}")
    return problems


def shown(path):
    """A path as it reads in a report, whether or not it is inside the repo."""
    try:
        return str(Path(path).resolve().relative_to(ROOT))
    except ValueError:
        return str(path)


def search_index(pages):
    rows = []
    for name, title, _, _ in PAGES:
        html_text, headings = pages[name]
        text = re.sub(r"<[^>]+>", " ", html_text)
        text = html.unescape(re.sub(r"\s+", " ", text)).strip()
        sections = []
        for block in re.split(r'(?=<h[1-6] id=")', html_text):
            anchor = re.match(r'<h[1-6] id="([^"]+)"', block)
            if anchor:
                content = html.unescape(re.sub(r"<[^>]+>", " ", block))
                sections.append([anchor.group(1), " ".join(content.lower().split())])
        rows.append(
            {
                "sections": sections,
                "page": name,
                "title": title,
                "headings": [heading["text"] for heading in headings],
                "text": text,
            }
        )
    return rows


STYLE = """\
:root { color-scheme: light dark; --fg:#22252a; --muted:#5c636e; --bg:#fbfaf8;
  --surface:#fff; --line:#e3e0da; --accent:#934012; }
@media (prefers-color-scheme: dark) { :root { --fg:#e8e6e3; --muted:#a2a8b1;
  --bg:#17191c; --surface:#1e2126; --line:#2f343a; --accent:#ffb477; } }
* { box-sizing: border-box; }
body { margin:0; background:var(--bg); color:var(--fg);
  font:16px/1.6 -apple-system, "Segoe UI", Inter, system-ui, sans-serif; }
a { color:var(--accent); }
header { border-bottom:1px solid var(--line); background:var(--surface);
  position:sticky; top:0; z-index:2; }
header .bar { display:flex; gap:16px; align-items:center; max-width:1180px;
  margin:0 auto; padding:10px 20px; }
header strong { font-size:17px; letter-spacing:.2px; }
header input { margin-left:auto; width:240px; padding:6px 10px; border-radius:6px;
  border:1px solid var(--line); background:var(--bg); color:inherit; }
.layout { display:grid; grid-template-columns:240px minmax(0,1fr); gap:36px;
  max-width:1180px; margin:0 auto; padding:24px 20px 80px; }
nav ul { list-style:none; margin:0; padding:0; }
nav a { display:block; padding:5px 10px; border-radius:6px; text-decoration:none;
  color:var(--fg); font-size:14.5px; }
nav a:hover { background:var(--surface); }
nav a.active { background:var(--surface); color:var(--accent); font-weight:600; }
main { min-width:0; }
h1,h2,h3,h4 { line-height:1.25; margin:1.6em 0 .5em; }
h1 { font-size:31px; margin-top:0; }
h2 { font-size:23px; border-bottom:1px solid var(--line); padding-bottom:6px; }
h3 { font-size:18.5px; }
h1 .anchor,h2 .anchor,h3 .anchor,h4 .anchor { opacity:0; margin-left:8px;
  font-size:.7em; text-decoration:none; }
h1:hover .anchor,h2:hover .anchor,h3:hover .anchor,h4:hover .anchor { opacity:.6; }
code { font-family:"JetBrains Mono", ui-monospace, Consolas, monospace; font-size:.9em;
  background:rgba(127,127,127,.14); padding:1px 5px; border-radius:4px; }
pre { background:var(--surface); border:1px solid var(--line); border-radius:8px;
  padding:12px 14px; overflow-x:auto; }
pre code { background:none; padding:0; }
table { border-collapse:collapse; width:100%; margin:1em 0; font-size:14.5px; }
th,td { border:1px solid var(--line); padding:6px 10px; text-align:left;
  vertical-align:top; }
th { background:var(--surface); }
hr { border:0; border-top:1px solid var(--line); margin:2em 0; }
.muted { color:var(--muted); font-size:14px; }
.results { list-style:none; padding:0; }
.results button { width:100%; text-align:left; border:1px solid var(--line);
  background:var(--surface); color:inherit; padding:8px 10px; border-radius:6px;
  cursor:pointer; margin-bottom:6px; }
.results small { color:var(--muted); display:block; }
html { scroll-padding-top:85px; }
header .bar { min-height:64px; }
.brand { display:flex; gap:9px; align-items:center; font-size:20px; font-weight:700; color:inherit; text-decoration:none; }
.brand img { width:32px; }
.download { color:#211a14; background:#ffae64; font-size:14px; padding:7px 14px; border-radius:6px; font-weight:650; text-decoration:none; }
header input { font:inherit; font-size:14px; width:min(32vw,340px); }
nav { position:sticky; top:82px; max-height:calc(100vh - 96px); overflow:auto; align-self:start; }
nav a.active { box-shadow:inset 3px 0 var(--accent); }
nav li:nth-child(13) { margin-top:14px; border-top:1px solid var(--line); padding-top:14px; }
main { overflow-wrap:anywhere; }
main img { display:block; width:100%; border-radius:9px; border:1px solid var(--line); }
main ol { padding-left:1.6em; }
main li { margin:.45em 0; }
main li::marker { color:var(--accent); font-weight:700; }
main a { text-underline-offset:3px; }
main p { max-width:76ch; }
h1 { font-size:clamp(29px,3vw,42px); letter-spacing:-.035em; }
h1 + p { color:var(--muted); font-size:18px; }
:focus-visible { outline:2px solid var(--accent); outline-offset:2px; }
.anchor:focus-visible { opacity:1; }
.results button:hover { border-color:var(--accent); }
#menu { display:none; }
@media (max-width:820px) {
  .layout { grid-template-columns:1fr; padding:16px; gap:12px; }
  nav { position:static; max-height:none; }
  header .bar { gap:8px; flex-wrap:wrap; padding:8px 14px; }
  header input { order:4; width:100%; }
  .download { margin-left:auto; }
  #menu { display:block; color:inherit; border:1px solid var(--line); background:var(--surface); padding:7px; border-radius:5px; }
  #menu[aria-expanded=false] { color:var(--accent); }
  body:has(#menu[aria-expanded=false]) nav { display:none; }
  html { scroll-padding-top:116px; }
  table { display:block; overflow:auto; }
}
"""


def page_html(name, title, body, active):
    nav = "\n".join(
        f'<li><a href="{entry[0]}.html"'
        + (' class="active" aria-current="page"' if entry[0] == active else "")
        + f">{html.escape(entry[1])}</a></li>"
        for entry in PAGES
    )
    return f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{html.escape(title)} · {TITLE}</title>
<link rel="icon" href="kiln.png">
<link rel="stylesheet" href="style.css">
</head>
<body>
<header><div class="bar"><a class="brand" href="index.html"><img src="kiln.png" alt="">Kiln</a>
<button id="menu" aria-controls="guides" aria-expanded="true">Guides</button>
<input id="q" type="search" placeholder="Search guides   /" aria-label="Search">
<a class="download" href="https://github.com/anand34577/kiln/releases/latest">Download</a>
</div></header>
<div class="layout">
<nav id="guides" aria-label="Guides"><ul>
{nav}
</ul>
<p class="muted">Kiln {version_line()}</p></nav>
<main>
<ul class="results" id="results" hidden></ul>
<div id="page">
{body}
</div>
</main>
</div>
<script src="index.js"></script>
<script src="search.js"></script>
</body>
</html>
"""


def version_line():
    manifest = ROOT / "Cargo.toml"
    match = re.search(r'(?m)^version = "([^"]+)"', manifest.read_text(encoding="utf-8"))
    return match.group(1) if match else ""


SEARCH = """\
const menu = document.getElementById("menu");
menu.setAttribute("aria-expanded", "false");
menu.onclick = () => menu.setAttribute("aria-expanded", String(menu.getAttribute("aria-expanded") !== "true"));
const input = document.getElementById('q');
const results = document.getElementById('results');
const page = document.getElementById('page');
const index = window.kilnIndex;
input.addEventListener("keydown", event => {
  if (event.key === "Escape") { input.value = ""; input.dispatchEvent(new Event("input")); }
});
document.addEventListener("keydown", event => {
  if (event.key === "/" && document.activeElement !== input) { event.preventDefault(); input.focus(); }
});
input.addEventListener('input', () => {
  const query = input.value.trim().toLowerCase();
  results.replaceChildren();
  if (query.length < 2) { results.hidden = true; page.hidden = false; return; }
  const hits = [];
  for (const row of index) {
    const haystack = row.text.toLowerCase();
    const at = haystack.indexOf(query);
    if (at === -1 && !row.title.toLowerCase().includes(query)) continue;
    hits.push({row, at: haystack.lastIndexOf(' ', Math.max(0, at)) + 1});
  }
  results.hidden = false;
  page.hidden = hits.length > 0;
  for (const {row, at} of hits.slice(0, 20)) {
    const item = document.createElement('li');
    const button = document.createElement('button');
    const heading = document.createElement("strong");
    heading.textContent = row.title;
    const excerpt = document.createElement("small");
    excerpt.textContent = row.text.slice(at, at + 140) + "…";
    button.append(heading, excerpt);
    button.onclick = () => {
      const section = row.sections.find(([, text]) => text.includes(query));
      input.value = "";
      input.dispatchEvent(new Event("input"));
      location.href = row.page + ".html" + (section ? "#" + section[0] : "");
    };
    item.appendChild(button);
    results.appendChild(item);
  }
  if (!hits.length) {
    const item = document.createElement('li');
    item.textContent = 'Nothing matched “' + input.value + '”.';
    results.appendChild(item);
    page.hidden = true;
  }
});
"""


def write(site, pages):
    site.mkdir(parents=True, exist_ok=True)
    for name, title, _, _ in PAGES:
        body, _ = pages[name]
        (site / f"{name}.html").write_text(
            page_html(name, title, body, name), encoding="utf-8"
        )
    for name in ["editor", "memory", "serial"]:
        source = ROOT / f"assets/screenshots/screenshot-{name}.png"
        shutil.copyfile(source, site / source.name)
    shutil.copyfile(ROOT / "assets/icon/kiln-64.png", site / "kiln.png")
    (site / "style.css").write_text(STYLE, encoding="utf-8")
    (site / "search.js").write_text(SEARCH, encoding="utf-8")
    (site / "index.js").write_text("window.kilnIndex = " + json.dumps(search_index(pages)) + ";", encoding="utf-8")
    (site / "search-index.json").write_text(
        json.dumps(search_index(pages), indent=1) + "\n", encoding="utf-8"
    )
    (site / ".nojekyll").write_text("", encoding="utf-8")


def write_wiki(wiki):
    """Mirror the pages as Wiki Markdown, keeping their own link style."""
    wiki.mkdir(parents=True, exist_ok=True)
    for name, _, path, wiki_name in PAGES:
        text = path.read_text(encoding="utf-8")
        (wiki / f"{wiki_name}.md").write_text(_rewrite_markdown(text, path), encoding="utf-8")
    for part in ["_Sidebar.md", "_Footer.md"]:
        shutil.copyfile(ROOT / "docs/wiki" / part, wiki / part)


def _rewrite_markdown(text, from_source):
    """Wiki pages link to other Wiki pages, so relative .md links are mapped."""
    def replace(match):
        label, target = match.group(1), match.group(2)
        return f"[{label}]({rewrite_link(target, from_source, for_wiki=True)})"

    return re.sub(r"\[([^\]]+)\]\(([^)]+)\)", replace, text)


def build():
    problems = check(verbose=False)
    if problems:
        for problem in problems:
            print(f"broken: {problem}")
        return 1
    pages = {}
    for name, _, path, _ in PAGES:
        pages[name] = render(path.read_text(encoding="utf-8"), path)
    site = OUT / "site"
    write(site, pages)
    write_wiki(OUT / "wiki")
    print(f"Built {len(PAGES)} pages into {site.relative_to(ROOT)} and "
          f"{(OUT / 'wiki').relative_to(ROOT)}")
    return 0


def serve(port):
    import functools
    import http.server
    import socketserver

    handler = functools.partial(
        http.server.SimpleHTTPRequestHandler, directory=str(OUT / "site")
    )
    with socketserver.TCPServer(("127.0.0.1", port), handler) as httpd:
        print(f"http://127.0.0.1:{port}/ (Ctrl+C stops it)")
        httpd.serve_forever()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="only report broken links")
    parser.add_argument("--serve", nargs="?", const=8000, type=int, metavar="PORT")
    arguments = parser.parse_args()
    if arguments.check:
        sys.exit(1 if check() else 0)
    status = build()
    if status:
        sys.exit(status)
    if arguments.serve:
        serve(arguments.serve)
