"""Offline numerical regression checks, no camera recordings required."""
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import xml.etree.ElementTree as ET

import numpy as np

import multicam_fx as fx
import multicam_nle as nle
from seam_residual import correct


class Finish(unittest.TestCase):
    def test_projection(self):
        lens = (6912, 0, 0, 2.4, 7200, 7200, 3872, 3872, *([0]*13))
        x = np.array([-1.,0.,1.])
        u,v = fx.project(x,0,lens)
        np.testing.assert_allclose(u+u[::-1],1)
        self.assertTrue(u[2]>.7)
        self.assertEqual(u[1],.5)
        np.testing.assert_allclose(v,.5)

    def test_drift_and_negative_trim(self):
        rng = np.random.default_rng(101)
        def sample(path,t,length):
            # Each window has a distinct random signal and an independently timed copy.
            if path=='ref':
                self.window = rng.normal(0,.1,16000).astype('f')
                self.time = t+1
                return self.window
            pos = round((self.time-1+.15+.0002*self.time-t)*8000)
            return np.pad(self.window,(pos,round(length*8000)-pos-len(self.window)))
        with patch.object(fx,'duration',return_value=90), patch.object(fx,'audio',sample):
            offset,rate,n = fx.clock('ref','copy')
            self.assertAlmostEqual(offset,.15,delta=.0001)
            self.assertAlmostEqual(rate,1.0002,delta=.000002)
            self.assertEqual(n,9)
        trims = fx.timing([0,-200],[1,1.0002])
        self.assertAlmostEqual(trims[0]*1.0002,.2)
        self.assertAlmostEqual(trims[1],0)
        with self.assertRaises(ValueError):
            fx.timing([0,0],[1,float('nan')])

    def test_ambiguous_audio(self):
        a = np.random.default_rng(5).normal(size=9000).astype('f')
        self.assertIsNone(fx.locate(a,np.tile(a,2)))
        self.assertIsNone(fx.locate(a*0,a))

    def test_empty_seam(self):
        a = np.zeros((3600,151),'f')
        b,n = correct(a,a,np.ones_like(a,bool))
        self.assertEqual(n,0)
        np.testing.assert_array_equal(a,b)

    def test_cache_splits_on_cut_and_time(self):
        self.assertEqual(list(nle.render.__globals__['shots']([dict(i=0,t=0),dict(i=1,t=31.01)],940)),
                         [(0,0,900),(0,900,931),(1,931,940)])

    def test_xml(self):
        with tempfile.TemporaryDirectory() as tmp:
            d = Path(tmp)
            nle.xml(d,[d/'A & B.mov',d/'C.mov'],[dict(i=0,frame=0),dict(i=1,frame=61)],100,960,540,True)
            fc = ET.parse(d/'Camera-edit.fcpxml')
            clips = fc.findall('.//asset-clip')
            self.assertEqual(clips[1].attrib['start'],'61/30s')
            self.assertEqual(clips[1].attrib['duration'],'39/30s')
            self.assertIn('%26',fc.find('.//media-rep').attrib['src'])
            x = ET.parse(d/'Camera-edit.xml')
            self.assertEqual([i.text for i in x.findall('./sequence/media/video/track/clipitem/in')],['0','61'])
            self.assertEqual(len(x.findall('./sequence/media/audio/track')),2)
