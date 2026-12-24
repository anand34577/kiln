import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

import docs


class VersionTest(unittest.TestCase):
    def test_an_old_version_is_reported(self):
        text = "Kiln 0.4 and kiln-0.8.1-linux and | 0.8.x | Yes |, not 0.3.0 alone"
        self.assertEqual(docs.old_versions(text, "0.8.1"), ["0.4"])
        self.assertEqual(docs.old_versions("Kiln 0.8", "0.80.1"), ["0.8"])


class ConvertTest(unittest.TestCase):
    def render(self, text, source=Path("docs/example.md"), for_wiki=False):
        return docs.render(text, source, for_wiki)

    def test_headings_get_unique_anchors(self):
        html, headings = self.render("## Build it\n\n## Build it\n")
        self.assertEqual([h["text"] for h in headings], ["Build it", "Build it"])
        self.assertIn('id="build-it"', html)
        self.assertIn('id="build-it-1"', html)

    def test_guide_images_and_multiline_steps(self):
        home = docs.ROOT / "docs/wiki/Home.md"
        page, _ = self.render("1. [Install](Getting-Started)\n   then open Blink.\n2. Verify.\n", home)
        self.assertIn('href="install.html">Install</a> then open Blink.</li>', page)
        page, _ = self.render("![Editor](../../assets/screenshots/screenshot-editor.png)", home)
        self.assertIn('<img src="screenshot-editor.png"', page)
        self.assertNotIn("<iframe>", self.render("**<iframe>**")[0])

    def test_a_table_becomes_a_table(self):
        html, _ = self.render("| Tool | Risk |\n| --- | --- |\n| `compile` | Write |\n")
        self.assertIn("<table><thead><tr>", html)
        self.assertIn("<th>Tool</th>", html)
        self.assertIn("<td>Write</td>", html)
        self.assertEqual(html.count("<tr>"), 2)

    def test_code_blocks_are_escaped_and_labelled(self):
        html, _ = self.render("```powershell\n./tools/package.ps1\n```\n")
        self.assertIn('<pre><code class="language-powershell">./tools/package.ps1</code></pre>', html)
        html, _ = self.render("```\nif (a < b) { }\n```\n")
        self.assertIn("if (a &lt; b) { }", html)

    def test_inline_markup_and_stray_html(self):
        html, _ = self.render("Use `pinMode()` and **never** <kiln_secrets.h>.\n")
        self.assertIn("<code>pinMode()</code>", html)
        self.assertIn("<strong>never</strong>", html)
        self.assertIn("&lt;kiln_secrets.h&gt;", html)

    def test_nested_lists_keep_their_levels(self):
        html, _ = self.render("- one\n  - two\n- three\n")
        self.assertEqual(html.count("<ul>"), 2)
        self.assertEqual(html.count("<li>"), 3)
        self.assertEqual(html.count("</ul>"), 2)

    def test_relative_links_point_at_the_published_page(self):
        html, _ = self.render("[guide](DEVELOPING.md#verify)\n")
        self.assertIn('href="developing.html#verify"', html)
        html, _ = self.render("[guide](DEVELOPING.md)\n", for_wiki=True)
        self.assertIn('href="Developing-Kiln"', html)

    def test_unsafe_links_are_neutralized(self):
        page, _ = self.render("[example](javascript:ignored)")
        self.assertIn('href="#"', page)

    def test_external_links_are_left_alone(self):
        html, _ = self.render("[site](https://example.org/a?b=1)\n")
        self.assertIn('href="https://example.org/a?b=1"', html)


class CheckTest(unittest.TestCase):
    def test_every_published_page_exists(self):
        self.assertEqual(docs.check(verbose=False), [])

    def test_a_missing_target_is_reported(self):
        with TemporaryDirectory() as folder:
            page = Path(folder) / "page.md"
            page.write_text("See [the guide](nowhere.md).\n", encoding="utf-8")
            problems = docs.check([("page", "Page", page, "Page")], verbose=False)
        self.assertTrue(any("nowhere.md does not exist" in p for p in problems), problems)

    def test_a_missing_anchor_is_reported(self):
        with TemporaryDirectory() as folder:
            page = Path(folder) / "page.md"
            other = Path(folder) / "other.md"
            other.write_text("# Real heading\n", encoding="utf-8")
            page.write_text("See [it](other.md#not-there).\n", encoding="utf-8")
            problems = docs.check(
                [("page", "Page", page, "Page"), ("other", "Other", other, "Other")],
                verbose=False,
            )
            anchors = docs.anchors(other.read_text(encoding="utf-8"))
        self.assertTrue(any("no heading #not-there" in p for p in problems), problems)
        self.assertEqual(anchors, {"real-heading"})


class BuildTest(unittest.TestCase):
    def test_the_site_and_wiki_are_written(self):
        self.assertEqual(docs.build(), 0)
        site = docs.OUT / "site"
        wiki = docs.OUT / "wiki"
        self.assertTrue((site / "index.html").is_file())
        self.assertTrue((site / "style.css").is_file())
        self.assertTrue((site / "search.js").is_file())
        rows = json.loads((site / "search-index.json").read_text(encoding="utf-8"))
        self.assertEqual(len(rows), len(docs.PAGES))
        self.assertTrue(all(row["title"] and row["text"] for row in rows))
        self.assertTrue((wiki / "Home.md").is_file())
        self.assertIn("(Quick-start)", (wiki / "Home.md").read_text(encoding="utf-8"))
        for name, _, _, wiki_name in docs.PAGES:
            if name == "index":
                continue
            self.assertTrue((wiki / f"{wiki_name}.md").is_file(), wiki_name)


if __name__ == "__main__":
    unittest.main()
