"""Tests for encrypted_figures.py. Run: python -m unittest tools/model-index/test_encrypted_figures.py"""
import contextlib, io, json, os, sys, unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import encrypted_figures as F  # noqa: E402

FACTS = os.path.join(HERE, '..', '..', 'crates', 'bs-models', 'src', 'equiv_multi', 'encrypted_facts.json')
PAGE = 'Output current limit   220   400   600   mA\nDropout   IOUT = 200 mA   VOUT <= 3.3 V   100   175   mV\nPSRR   f = 1 kHz   66   dB\nEnable high   1.7   V\n'


def figures(**kw):
    g = {'doc': 'x/A.pdf', 'family': 'ldo', 'template': 'ldo', 'missing': {'load_reg': 'no typical'},
         'values': {'ilim': [0.4, 'A', 1, '400'], 'vdo': [0.1, 'V', 1, '100'], 'i_vdo': [0.2, 'A', 1, '200 mA'], 'ven_min': [1.7, 'V', 1, '1.7']},
         'parts': {'aa': {'mpn': 'A33', 'values': {'vset': [3.3, 'V', 1, '3.3 V']}},
                   'bb': {'mpn': 'A15', 'values': {'vset': [1.5, 'V', 1, '1.7']}, 'drop': ['vdo', 'i_vdo'], 'missing': {'vdo': 'below the minimum input'}}}}
    g.update(kw)
    return {'docs': {'x/A.pdf': {'url': 'u', 'sha256': 's'}}, 'groups': [g]}


class Token(unittest.TestCase):
    def test_a_number_never_matches_inside_a_longer_one(self):
        self.assertEqual(F.token_line(PAGE, '400'), 1)
        self.assertIsNone(F.token_line(PAGE, '40'))
        self.assertIsNone(F.token_line(PAGE, '3'))
        self.assertIsNone(F.token_line(PAGE, '7'))
        self.assertEqual(F.token_line(PAGE, '200 mA'), 2)
        self.assertEqual(F.token_line('200mA', '200 mA'), 1)
        self.assertEqual(F.token_line('f = 500 kHz\n   500  \n', '=500'), 2)
        self.assertIsNone(F.token_line('f = 500 kHz\n', '=500'))


class Build(unittest.TestCase):
    def test_shared_own_dropped_and_missing_figures(self):
        parts, bad = F.build(figures(), lambda d: [PAGE])
        self.assertEqual(bad, [])
        self.assertEqual(parts['aa']['values']['vdo'], {'v': 0.1, 'unit': 'V', 'doc': 'x/A.pdf', 'page': 1, 'line': 2})
        self.assertEqual(parts['aa']['missing'], ['load_reg'])
        self.assertNotIn('vdo', parts['bb']['values'])
        self.assertEqual(parts['bb']['missing'], ['load_reg', 'vdo'])
        self.assertNotIn('en_low', parts['aa']['values'])

    def test_an_active_low_enable_is_a_figure_of_its_threshold_row(self):
        parts, _ = F.build(figures(enable='low'), lambda d: [PAGE])
        self.assertEqual(parts['aa']['values']['en_low'], {'v': 1.0, 'unit': 'flag', 'doc': 'x/A.pdf', 'page': 1, 'line': 4})

    def test_a_figure_that_is_not_on_its_page_is_a_problem(self):
        fig = figures()
        fig['groups'][0]['values']['ilim'] = [0.45, 'A', 1, '450']
        _, bad = F.build(fig, lambda d: [PAGE])
        self.assertEqual(len(bad), 2)
        self.assertIn('"450" is not on page 1', bad[0])
        fig['groups'][0]['values']['ilim'] = [0.4, 'A', 2, '400']
        self.assertEqual(len(F.build(fig, lambda d: [PAGE])[1]), 2)

    def test_a_missing_or_other_pdf_writes_nothing(self):
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            fp, facts = os.path.join(d, 'f.json'), os.path.join(d, 'facts.json')
            with open(fp, 'w') as f:
                json.dump(figures(), f)
            with open(facts, 'w') as f:
                f.write('{"count": 0, "parts": {}}')
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                self.assertEqual(F.main(['--pdf', d, '--facts', facts, '--figures', fp]), 1)
            self.assertIn('no PDF, download u', out.getvalue())
            os.makedirs(os.path.join(d, 'x'))
            with open(os.path.join(d, 'x', 'A.pdf'), 'w') as f:
                f.write('other')
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                self.assertEqual(F.main(['--pdf', d, '--facts', facts, '--figures', fp]), 1)
            self.assertIn('another revision', out.getvalue())
            with open(facts) as f:
                self.assertEqual(f.read(), '{"count": 0, "parts": {}}')


class Shipped(unittest.TestCase):
    """The shipped figures file and the facts the live view runs on."""

    @classmethod
    def setUpClass(cls):
        with open(F.FIGURES, encoding='utf-8') as f:
            cls.fig = json.load(f)
        with open(FACTS, encoding='utf-8') as f:
            cls.facts = json.load(f)['parts']

    def test_the_facts_hold_every_figure_of_the_file(self):
        n = 0
        for g in self.fig['groups']:
            for pid, p in g['parts'].items():
                fact = self.facts[pid]
                self.assertEqual((fact['mpn'], fact['doc']), (p['mpn'], g['doc']))
                for k, (v, unit, page, _) in F.part_figures(g, p).items():
                    x = fact['values'][k]
                    self.assertEqual((x['v'], x['unit'], x['page']), (v, unit, page), '%s %s' % (p['mpn'], k))
                    n += 1
                self.assertEqual(fact['missing'], F.part_missing(g, p), p['mpn'])
        self.assertGreater(n, 2000)

    def test_a_printed_number_is_the_value_in_some_unit(self):
        # the typical slip of a figure read by hand: the token says 45, the value 54
        for g in self.fig['groups']:
            for p in g['parts'].values():
                for k, (v, unit, page, tok) in F.part_figures(g, p).items():
                    nums = [float(x) for x in __import__('re').findall(r'\d+(?:\.\d+)?', tok)]
                    if k in ('ilim', 'ilim_min', 'iq', 'psrr_db', 'vdo', 'i_vdo', 'ven', 'ven_min', 'vref', 'line_pct_v') and nums:
                        ok = any(abs(v * m / x - 1) < 1e-6 for x in nums if x for m in (1, 1e3, 1e6, 1e9))
                        self.assertTrue(ok, '%s %s: %r against "%s"' % (p['mpn'], k, v, tok))

    def test_every_document_has_a_public_address_and_a_hash(self):
        for d, x in self.fig['docs'].items():
            self.assertTrue(x['url'].startswith('https://'), d)
            self.assertEqual(len(x['sha256']), 64, d)
        self.assertEqual({g['doc'] for g in self.fig['groups']}, set(self.fig['docs']))


if __name__ == '__main__':
    unittest.main(verbosity=2)
