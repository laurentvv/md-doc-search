"""Unit tests of the corpus scripts: python -m unittest discover scripts"""

import contextlib
import io
import tempfile
import unittest
from pathlib import Path

import fetch_docs
from godot_epub import html_to_markdown

BASE = "https://docs.godotengine.org/en/stable/"
FRENCH = """# docs.godotengine.org
## Vérification de sécurité en cours
Ce site utilise un service de sécurité.
## Vérification réussie. En attente de la réponse de docs.godotengine.org.
Enable JavaScript and cookies to continue
"""
ENGLISH = "# Just a moment...\nEnable JavaScript and cookies to continue\n"


def page(name, body):
    return f"> Source: {BASE}{name}.html\n\n{body}\n---\n\n"


class FakeEpub:
    def page(self, name):
        return "# Recovered\n\nreal text\n" if name == "b" else None


class ChallengePages(unittest.TestCase):
    def test_french_and_english_variants_are_detected(self):
        for body in (FRENCH, ENGLISH):
            self.assertTrue(fetch_docs.is_challenge_page(body.splitlines(True)))

    def test_real_pages_that_mention_the_words_are_kept(self):
        for body in (
            "# FAQ\nSome sites say Just a moment... then Enable JavaScript and "
            "cookies to continue\n",
            "# Just a moment...\nA page about waiting.\n",
            "# Crawling\n```\n" + ENGLISH + "```\n",
            ENGLISH + "real documentation\n" * 200,
        ):
            self.assertFalse(fetch_docs.is_challenge_page(body.splitlines(True)))

    def test_pages_are_recovered_or_dropped_with_their_url(self):
        text = page("a", "# A\nkept") + page("b", FRENCH) + page("c", ENGLISH)
        lines, total, recovered, dropped = fetch_docs.replace_challenge_pages(
            text.splitlines(True), FakeEpub())
        out = "".join(lines)
        self.assertEqual((total, recovered, dropped),
                         (3, [BASE + "b.html"], [BASE + "c.html"]))
        self.assertTrue(out.startswith(page("a", "# A\nkept")))
        self.assertIn(f"> Source: {BASE}b.html\n\n# Recovered\n", out)
        self.assertNotIn("c.html", out)

    def run_process(self, good, bad):
        text = "".join(page(f"g{i}", "# G\ntext") for i in range(good))
        text += "".join(page(f"x{i}", FRENCH) for i in range(bad))
        with tempfile.TemporaryDirectory() as tmp:
            raw, clean = Path(tmp, "raw.md"), Path(tmp, "clean.md")
            raw.write_text(text, encoding="utf-8")
            clean.write_text("previous", encoding="utf-8")
            err = io.StringIO()
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(err):
                try:
                    fetch_docs.process("godot", raw, clean, False)
                    code = 0
                except SystemExit as e:
                    code = e.code
            return code, clean.read_text(encoding="utf-8"), err.getvalue()

    def test_unreadable_epub_aborts_cleanly(self):
        with tempfile.TemporaryDirectory() as tmp:
            broken = Path(tmp, "broken.zip")
            broken.write_bytes(b"not a zip")
            with self.assertRaisesRegex(SystemExit, "not a readable EPUB"):
                fetch_docs.open_godot_epub(broken, Path("godot_docs_stable_48.md"))

    def test_few_challenge_pages_warn_and_many_abort(self):
        code, clean, err = self.run_process(99, 1)
        self.assertEqual(code, 0)
        self.assertNotIn("x0.html", clean)
        self.assertIn(BASE + "x0.html", err)
        code, clean, err = self.run_process(9, 1)
        self.assertIn("abort", str(code))
        self.assertEqual(clean, "previous")


class GodotSignatures(unittest.TestCase):
    def promote(self, body, name="classes/class_timer"):
        head = f"> Source: {BASE}{name}.html\n"
        lines, count = fetch_docs.promote_godot_signatures((head + body).splitlines(True))
        return "".join(lines)[len(head):], count

    def test_callables_become_headings(self):
        for line, heading in (
            ("bool **is_stopped**() const 🔗", "bool is_stopped() const"),
            ("**@export**() 🔗", "@export()"),
            ("AABB **operator ***(right: Transform3D) 🔗", "AABB operator *(right: Transform3D)"),
            ("float **operator ****(right: float) 🔗", "float operator **(right: float)"),
            ("Array[int] **ids**(a: int = max(1, 2)) 🔗", "Array[int] ids(a: int = max(1, 2))"),
            (f"[Variant]({BASE}classes/class_variant.html#x) **abs**(x: Variant)) "
             f"[🔗]({BASE}classes/class_%40globalscope.html#abs)", "Variant abs(x: Variant)"),
            ("int **clampi**(v: int, lo: int = f(1)), lo: int = f(1)) vararg 🔗",
             "int clampi(v: int, lo: int = f(1)) vararg"),
            ("int **f**(a: int) const, a: int) 🔗", "int f(a: int) const, a: int)"),
        ):
            self.assertEqual(self.promote(line + "\n"), (f"### {heading}\n", 1))

    def test_other_lines_are_kept(self):
        body = ("bool **paused** = `false` 🔗\n * void **set_paused**(value: bool)\n"
                "**Note:** see **start**(time) for more\n```\nint **x**() 🔗\n```\n")
        self.assertEqual(self.promote(body), (body, 0))
        line = "vec4 **texture**(sampler2D s) 🔗\n"
        self.assertEqual(self.promote(line, "tutorials/shader_functions"), (line, 0))

    def test_constructor_overloads_without_permalink(self):
        text, count = self.promote("## Constructor Descriptions\nAABB **AABB**(a: int) 🔗\n"
                                   "One.\nAABB **AABB**(b: int)\n## Method Descriptions\n"
                                   "void **f**()\n")
        self.assertEqual(count, 2)
        self.assertIn("One.\n### AABB AABB(b: int)\n", text)

    def test_heading_anchors_are_stripped(self):
        self.assertEqual(self.promote(f'## Constants[]({BASE}c.html#c "Link to this heading")\n')[0],
                         "## Constants\n")


class EpubMarkdown(unittest.TestCase):
    def convert(self, body):
        return html_to_markdown(f"<html><head><title>x</title></head><body>{body}</body></html>")

    def test_headings_inline_marks_and_links(self):
        self.assertEqual(self.convert(
            '<h2>Set\n up</h2><p>Use <a href="x"><span>Input</span></a>\n<code><span>a b</span>'
            '</code> and <strong>bold </strong>text<span class="link-target"> [http://e.org]'
            '</span>.<img alt="i" src="i.png" /></p>'),
            "## Set up\n\nUse Input `a b` and **bold** text.\n")

    def test_code_keeps_language_lines_and_inner_fences(self):
        self.assertEqual(self.convert(
            '<div class="highlight-gdscript notranslate"><pre><span></span># c\n\n'
            'var a &lt; 1\n</pre></div>'), "```gdscript\n# c\n\nvar a < 1\n```\n")
        self.assertEqual(self.convert("<pre>```\nx\n```</pre>"), "````\n```\nx\n```\n````\n")

    def test_admonition_title_sticks_to_its_text(self):
        self.assertEqual(self.convert(
            '<div class="admonition note"><p class="admonition-title">Note</p><p>One.</p>'
            '<p>Two.</p></div>'), "Note\nOne.\n\nTwo.\n")

    def test_nested_lists_and_code_in_a_list(self):
        self.assertEqual(self.convert(
            "<ul><li><p>a</p><ol><li>b</li></ol></li><li><p>c</p><pre>x\n  y</pre></li></ul>"),
            "* a\n\n  1. b\n* c\n\n```\nx\n  y\n```\n")

    def test_table_cells_stay_on_one_row(self):
        self.assertEqual(self.convert(
            "<table><thead><tr><th>K</th><th>V</th></tr></thead><tbody><tr><td><p>a|b</p>"
            "<p>c</p></td></tr></tbody></table>"),
            "| K | V |\n| --- | --- |\n| a\\|b c |  |\n")

    def test_malformed_markup_is_tolerated(self):
        self.assertEqual(self.convert("<section><p>a & b <b>c</p></section><p>d</p>"),
                         "a & b **c**\n\nd\n")


if __name__ == "__main__":
    unittest.main()
