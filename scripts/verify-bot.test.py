import copy
from pathlib import Path
import runpy
import unittest

policy = runpy.run_path(str(Path(__file__).with_name('verify-bot.py')))


class DependencyPolicy(unittest.TestCase):
    def test_stable_upgrades(self):
        for target in ('1.2.4', '1.3.0'):
            policy['bump']('1.2.3', target)
        for target in ('1.2.3', '1.0.0', '2.0.0', '1.3.0-rc.1', '*'):
            with self.assertRaises(ValueError):
                policy['bump']('1.2.3', target)

    def test_manifest(self):
        a = {'dependencies': {'test': {'version': '1.0.0'}}}
        b = {'dependencies': {'test': {'version': '1.1.0'}}}
        policy['check_manifest'](copy.deepcopy(a), b)
        b['dependencies']['test']['git'] = 'another source'
        with self.assertRaises(ValueError):
            policy['check_manifest'](a, b)

    def test_lock(self):
        old = {'name': 'test', 'version': '0.1.0', 'checksum': 'a',
               'source': 'registry+https://github.com/rust-lang/crates.io-index'}
        new = dict(old, version='0.1.1', checksum='b')
        check = policy['check_lock']
        check({'package': [old.copy()]}, {'package': [new.copy()]})
        for rows in ([dict(new, source='git')], [dict(new, version='1.0.0')],
                     [dict(new, dependencies=['a'])], [new, new], []):
            with self.assertRaises(ValueError):
                check({'package': [old.copy()]}, {'package': copy.deepcopy(rows)})


if __name__ == '__main__':
    unittest.main()
