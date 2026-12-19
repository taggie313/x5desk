import unittest
from unittest.mock import patch
import validate_sync as sync


class Validate(unittest.TestCase):
    def setUp(self):
        for name, result in [('duration', 69), ('clock', (.35,1.0002,9)),
                             ('audio', []), ('locate', (.1,))]:
            mock = patch.object(sync.fx,name,return_value=result)
            setattr(self,name,mock.start())
            self.addCleanup(mock.stop)

    def test_plan(self):
        result = sync.plan(['a','b'],[0,350])
        self.clock.assert_called_once_with('a','b',.35,2.)
        self.assertEqual(result['trims'],[0,.35])
        self.assertEqual(result['rates'],[1.,1.0002])
        check = result['checks'][0]
        self.assertEqual(check['validation_hits'],8)
        self.assertEqual(check['worst_ms'],0)
        self.assertGreater(check['offset_only_rms_ms'],7)

    def test_reject(self):
        for value in [None,(.104,)]:
            self.locate.return_value=value
            with self.assertRaises(ValueError):
                sync.validate('a','b')
        self.duration.return_value=20
        with self.assertRaisesRegex(ValueError,'28 shared'):
            sync.validate('a','b')

    def test_seeds(self):
        for seeds in ([1,2],[0],[0,float('nan')]):
            with self.assertRaises(ValueError):
                sync.plan(['a','b'],seeds)
