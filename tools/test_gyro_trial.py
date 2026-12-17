import unittest
from unittest.mock import patch

import cv2
import numpy as np

from gyro_compare import W,H,remap
from seam_temporal import BENCH,burst


class Native(unittest.TestCase):
    def test_stream_four_decodes_second_track_as_lens_zero(self):
        with patch('subprocess.check_output',return_value=bytes(8)) as run:
            BENCH['decode']('camera.insv',0,2)
            cmd = run.call_args.args[0]
            self.assertTrue(cmd[cmd.index('-filter_complex')+1].startswith('[0:v:1][0:v:0]'))
        with patch('subprocess.Popen') as proc:
            reader = proc.return_value.__enter__.return_value
            reader.stdout.read.return_value = bytes(8)
            reader.wait.return_value = 0
            list(burst('camera.insv',0,[0],2))
            cmd = proc.call_args.args[0]
            self.assertTrue(cmd[cmd.index('-filter_complex')+1].startswith('[0:v:1][0:v:0]'))

    def test_projection_inverts_native_pose(self):
        angle = .48
        c,s = np.cos(angle),np.sin(angle)
        r = np.array([[c,0,s],[0,1,0],[-s,0,c]])
        for yaw,target in [(90,[0,1,0]),(180,[0,0,-1]),(270,[0,-1,0])]:
            u,v = cv2.convertMaps(*remap(r,yaw),cv2.CV_32FC1)
            th = u[240,240]*2*np.pi/W
            ph = v[240,240]*np.pi/(H-1)
            world = [np.sin(ph)*np.cos(th),-np.sin(ph)*np.sin(th),np.cos(ph)]
            np.testing.assert_allclose(r@world,target,atol=.001)


if __name__=='__main__':
    unittest.main()
