"""Check how the browser displays source corrections alongside unanchored text."""

from pathlib import Path
from http.server import ThreadingHTTPServer
import sys
import threading
from browser_session import browser_page

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from review.model import read_json, write_json
from review.service import Handler
from book_working_fixture import WorkingBookFixture


class BrowserSourceDifferenceTests(WorkingBookFixture):
    def test_browser_shows_source_correction_and_unanchored_text_separately(self):
        write_json(self.root / 'pdf-to-markdown/02_preprocess/page_0001.json',
                   {'blocks': [{'block_id': 0, 'text': 'ADDO'}]})
        book = read_json(self.root / 'working/book.json')
        book['chapters'][0]['elements'][0]['md_text'] = (
            '{{text page=1 block=0 chars=0:4 replace=3:4 with="Q"}} '
            '{{accepted text="X"}} Y '
            r'$\\overline\{\\mathrm\{{{accepted text="AS"}}\}\}$')
        write_json(self.root / 'working/book.json', book)
        server = ThreadingHTTPServer(('127.0.0.1', 0), Handler)
        server.daemon_threads = True
        server.state = self.state
        threading.Thread(target=server.serve_forever, daemon=True).start()
        rendering = threading.Thread(target=self.state.render_loop, daemon=True)
        rendering.start()
        try:
            with browser_page(viewport={'width': 1400, 'height': 850}) as page:
                errors = []
                page.on('pageerror', lambda error: errors.append(str(error)))
                page.goto(f'http://127.0.0.1:{server.server_port}')
                page.wait_for_function('state?.can_accept && !loading')
                self.assertEqual(page.locator('#working .source-diff-correction').inner_text(), 'Q')
                self.assertEqual(page.locator('#working .source-diff-unanchored').first.inner_text(), 'X')
                self.assertEqual(page.locator('#working .source-diff-correction').get_attribute('title'),
                                 'PDF text: O → Working: Q')
                self.assertEqual(page.locator('#accepted .source-diff-correction').count(), 0)
                self.assertFalse(page.locator('#show-source-differences').is_checked())
                page.locator('#show-source-differences').check()
                self.assertTrue(page.locator('#working .chapter-content').first.evaluate(
                    "node => node.classList.contains('show-source-differences')"))
                pending_text = page.locator('#working .source-diff-pending').filter(has_text='Y')
                pending_text.wait_for(state='attached')
                self.assertEqual(pending_text.inner_text(), 'Y')
                self.assertNotEqual(pending_text.evaluate('node => getComputedStyle(node).backgroundColor'),
                                    page.locator('#working .source-diff-unanchored').first.evaluate(
                                        'node => getComputedStyle(node).backgroundColor'))
                self.assertNotEqual(pending_text.evaluate('node => getComputedStyle(node).backgroundColor'),
                                    page.locator('#working .source-diff-correction').evaluate(
                                        'node => getComputedStyle(node).backgroundColor'))
                math_addition = page.locator('#working .katex-html .source-diff-unanchored').filter(
                    has_text='AS')
                self.assertEqual(math_addition.count(), 1)
                self.assertNotEqual(math_addition.evaluate(
                    'node => getComputedStyle(node).backgroundColor'),
                    page.locator('#working .source-diff-correction').evaluate(
                        'node => getComputedStyle(node).backgroundColor'))
                page.locator('#book-actions').click()
                page.locator('[data-book-task="source_cleanup"]').click()
                page.wait_for_function('sourceCleanupReport?.findings?.length > 0')
                raw_index = page.evaluate('sourceCleanupReport.findings.findIndex(item => item.literal === "Y")')
                self.assertGreaterEqual(raw_index, 0)
                page.locator('#source-cleanup-findings .source-cleanup-row').nth(raw_index).locator('a').click()
                self.assertEqual(page.locator('#working .source-diff-focus').inner_text(), 'Y')
                self.assertFalse(errors)
        finally:
            self.state.stopping.set()
            with self.state.condition:
                self.state.condition.notify_all()
            server.shutdown()
            server.server_close()
            rendering.join(20)
