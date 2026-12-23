"""Markdown pages out of the official Godot documentation ePub (stdlib only).

Used by `fetch_docs.py godot --epub` to recover pages the crawler could not
read. The ePub holds the same Sphinx-rendered pages as docs.godotengine.org,
under the same paths (`tutorials/2d/2d_movement.xhtml`). The output follows the
style of the crawled corpus: link targets and images dropped, one paragraph per
line, admonition titles as plain lines.
"""

import io
import re
import zipfile
from html.parser import HTMLParser
from pathlib import Path

VOID_TAGS = {"area", "base", "br", "col", "hr", "img", "input", "link", "meta", "wbr"}
SKIPPED_TAGS = {"head", "hr", "img", "nav", "script", "style"}
# Containers and blocks; any other tag is inline text.
BLOCK_TAGS = {
    "article", "aside", "blockquote", "body", "center", "dd", "div", "dl", "dt",
    "figcaption", "figure", "h1", "h2", "h3", "h4", "h5", "h6", "html", "li",
    "ol", "p", "pre", "section", "table", "ul",
}
INLINE_MARKS = {"strong": "**", "b": "**", "em": "_", "i": "_"}
PLAIN_LANGUAGES = {"default", "none", "text"}
HIGHLIGHT_RE = re.compile(r"\bhighlight-([\w+#-]+)")
DOC_VERSION_RE = re.compile(r'<meta name="doc_version" content="([^"]+)"')


class Node:
    def __init__(self, tag, attrs=()):
        self.tag = tag
        self.classes = (dict(attrs).get("class") or "").split()
        self.children = []  # Node or str

    def text(self):
        return "".join(c if isinstance(c, str) else c.text() for c in self.children)

    def find_all(self, *tags):
        """Descendants with one of `tags`, in document order, not nested ones."""
        for child in self.children:
            if isinstance(child, Node):
                if child.tag in tags:
                    yield child
                else:
                    yield from child.find_all(*tags)


class TreeBuilder(HTMLParser):
    """Tolerant on purpose: a few pages of the ePub are not well-formed XML."""

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.root = Node("html")
        self.stack = [self.root]

    def handle_starttag(self, tag, attrs):
        node = Node(tag, attrs)
        self.stack[-1].children.append(node)
        if tag not in VOID_TAGS:
            self.stack.append(node)

    def handle_startendtag(self, tag, attrs):
        self.stack[-1].children.append(Node(tag, attrs))

    def handle_endtag(self, tag):
        for i in range(len(self.stack) - 1, 0, -1):
            if self.stack[i].tag == tag:
                del self.stack[i:]
                return

    def handle_data(self, data):
        self.stack[-1].children.append(data)


def inline(node):
    """Text of a node on one line, with code, bold and emphasis marks."""
    if isinstance(node, str):
        return node
    if node.tag in SKIPPED_TAGS or "link-target" in node.classes:
        return ""  # link-target: the URL the ePub builder prints after a link
    if node.tag == "br":
        return " "
    if node.tag in ("code", "pre"):
        body = " ".join(node.text().split())
        ticks = "``" if "`" in body else "`"
        return f"{ticks}{body}{ticks}" if body else ""
    body = "".join(
        f" {inline(c)} " if isinstance(c, Node) and c.tag in BLOCK_TAGS else inline(c)
        for c in node.children)
    mark = INLINE_MARKS.get(node.tag)
    if mark and body.strip():
        lead = body[:len(body) - len(body.lstrip())]
        tail = body[len(body.rstrip()):]
        return f"{lead}{mark}{body.strip()}{mark}{tail}"
    return body


def one_line(node):
    return " ".join(inline(node).split())


def code_block(node, language):
    code = node.text().strip("\n").rstrip()
    longest = max((len(run) for run in re.findall(r"`{3,}", code)), default=2)
    fence = "`" * (longest + 1)
    return [fence + ("" if language in PLAIN_LANGUAGES else language), *code.split("\n"), fence]


def table(node):
    out = [one_line(c) for c in node.find_all("caption")]
    rows = [[one_line(cell).replace("|", "\\|") for cell in tr.find_all("td", "th")]
            for tr in node.find_all("tr")]
    width = max(map(len, rows), default=0)
    if not width:
        return out
    for i, row in enumerate(rows):
        out.append("| " + " | ".join(row + [""] * (width - len(row))) + " |")
        if i == 0:
            out.append("|" + " --- |" * width)
    return out


def list_items(node):
    out = []
    items = [c for c in node.children if isinstance(c, Node) and c.tag == "li"]
    for number, item in enumerate(items, 1):
        marker = f"{number}. " if node.tag == "ol" else "* "
        in_code = None
        first = True
        for line in blocks(item):
            # Code stays at column 0: indented fences are not fences for the
            # search tool beyond three spaces.
            if in_code is not None:
                out.append(line)
                if line == in_code:
                    in_code = None
                continue
            fence = re.match(r"`{3,}", line)
            if fence:
                in_code = fence.group(0)
                if first:
                    out.append(marker.rstrip())
                out.append(line)
            elif line:
                out.append((marker if first else " " * len(marker)) + line)
            else:
                out.append("")
            first = False
    return out


def blocks(node, language=""):
    """Markdown lines of a block container; blocks are separated by a blank."""
    out, pending = [], []

    def add(lines):
        if lines:
            if out and out[-1] != "":
                out.append("")
            out.extend(lines)

    def flush():
        text = " ".join("".join(pending).split())
        pending.clear()
        if text:
            add([text])

    for child in node.children:
        if isinstance(child, str) or child.tag not in BLOCK_TAGS:
            if isinstance(child, str) or child.tag not in SKIPPED_TAGS:
                pending.append(inline(child))
            continue
        flush()
        tag = child.tag
        if tag[0] == "h" and tag[1:].isdigit():
            title = one_line(child)
            add([f"{'#' * int(tag[1:])} {title}"] if title else [])
        elif tag == "pre":
            add(code_block(child, language))
        elif tag == "table":
            add(table(child))
        elif tag in ("ul", "ol"):
            add(list_items(child))
        elif tag == "p" or "line" in child.classes:
            text = one_line(child)
            # A title sticks to its text, and so do the lines of a line block.
            after_title = "admonition" in node.classes and len(out) == 1
            if out and text and ("line" in child.classes or after_title):
                out.append(text)
            else:
                add([text] if text else [])
        elif tag == "dt":
            text = one_line(child)
            add([f"**{text.replace('**', '')}**"] if text else [])
        else:
            found = HIGHLIGHT_RE.search(" ".join(child.classes))
            add(blocks(child, found.group(1) if found else language))
    flush()
    return out


def html_to_markdown(html: str) -> str:
    parser = TreeBuilder()
    parser.feed(html)
    parser.close()
    body = next(parser.root.find_all("body"), parser.root)
    return "\n".join(blocks(body)) + "\n"


class GodotEpub:
    """Pages of a Godot ePub: the .epub itself or the .zip that wraps it."""

    def __init__(self, path: Path):
        archive = zipfile.ZipFile(path)
        inner = [n for n in archive.namelist() if n.lower().endswith(".epub")]
        if inner:
            archive = zipfile.ZipFile(io.BytesIO(archive.read(inner[0])))
        self.archive = archive
        self.names = set(archive.namelist())

    def version(self) -> str:
        """Documentation version the pages declare, e.g. `4.8`."""
        found = DOC_VERSION_RE.search(self._read("index.xhtml") or "")
        return found.group(1) if found else ""

    def page(self, name: str):
        """Markdown of page `name` (`tutorials/2d/2d_movement`), None if absent."""
        html = self._read(name + ".xhtml")
        return None if html is None else html_to_markdown(html)

    def _read(self, member):
        if member not in self.names:
            return None
        return self.archive.read(member).decode("utf-8", errors="replace")
