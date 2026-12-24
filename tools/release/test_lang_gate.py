"""Tests of the language pack release gate (lang_gate.py). Run: python -I tools/release/test_lang_gate.py"""
import json, os, sys, unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lang_gate as g

EN = {'_version': '1.3.0', 'File': 'File', 'Missing parameter {x}.': 'Missing parameter {x}.', 'Open': 'Open'}


def pack(**texts):
    p = {'_language_native': 'Polski', '_code': 'pl', '_version': '1.3.0'}
    p.update(texts)
    return p


def run(p):
    return g.problems('1.3.0', EN, {'pl': (p, g.pack_check(json.dumps(p), json.dumps(EN)))})


class LangGate(unittest.TestCase):
    def test_a_complete_pack_for_the_version_passes(self):
        self.assertEqual(run(pack(File='Plik', Open='Otwórz', **{'Missing parameter {x}.': 'Brak parametru {x}.'})), [])

    def test_a_missing_text_fails(self):
        self.assertTrue(any('1 texts missing' in p for p in run(pack(File='Plik', **{'Missing parameter {x}.': 'Brak {x}.'}))))

    def test_a_text_the_app_no_longer_has_fails(self):
        p = pack(File='Plik', Open='Otwórz', **{'A text of no version': 'Nie ma'}, **{'Missing parameter {x}.': 'Brak {x}.'})
        self.assertTrue(any('no longer in the app' in x for x in run(p)))

    def test_a_text_en_json_lacks_but_the_app_still_shows_is_kept(self):
        # a category name, an example title, a report heading and a tooltip with its key
        p = pack(File='Plik', Open='Otwórz', **{'Missing parameter {x}.': 'Brak {x}.', 'Latching relays': 'Przekaźniki bistabilne',
                 'LLC half bridge at resonance': 'Półmostek LLC w rezonansie', 'Named measurements': 'Nazwane pomiary', 'Rotate (Space)': 'Obróć (Space)'})
        self.assertEqual(run(p), [])

    def test_a_wrong_fill_fails(self):
        p = pack(File='Plik', Open='Otwórz', **{'Missing parameter {x}.': 'Brak parametru.'})
        self.assertTrue(any('wrong {x} fills' in x for x in run(p)))

    def test_a_pack_check_without_an_answer_says_why(self):
        node, g.NODE = g.NODE, sys.executable  # Python cannot read the .mjs file: no output, and the reason on stderr
        try:
            with self.assertRaises(SystemExit) as e:
                run(pack(File='Plik'))
        finally:
            g.NODE = node
        self.assertIn('gave no answer (exit 1): ', str(e.exception))
        self.assertIn('SyntaxError', str(e.exception))

    def test_a_pack_of_an_older_version_fails(self):
        p = pack(File='Plik', Open='Otwórz', **{'Missing parameter {x}.': 'Brak {x}.'})
        p['_version'] = '1.2.0'
        self.assertTrue(any('pl.json is for 1.2.0' in x for x in run(p)))

    def test_an_en_json_of_another_version_fails(self):
        self.assertTrue(any('en.json is for 1.2.0' in x for x in g.problems('1.3.0', dict(EN, _version='1.2.0'), {})))

    def test_the_build_scripts_and_publish_run_the_gate(self):
        root = g.ROOT
        for f in ('scripts/release/lib.sh', 'scripts/release/release.py', 'scripts/web/deploy-app.sh'):
            self.assertIn('lang_gate.py', open(os.path.join(root, f), encoding='utf-8').read(), f)


if __name__ == '__main__':
    unittest.main()
