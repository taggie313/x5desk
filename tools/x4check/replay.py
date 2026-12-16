"""Run the actual guide ID filter on a local v2 report ZIP, without USB."""
from pathlib import Path
import json, subprocess, sys, tempfile, zipfile

with tempfile.TemporaryDirectory() as temp:
    exe = Path(temp)/'filter'
    subprocess.run(['cc','-Wall','-Werror','-I',str(Path(__file__).resolve().parent),
                    '-x','c','-','-o',str(exe)],input=r'''
#include <stdio.h>
#include "usbids.h"
int main(void) {
    wchar_t id[512], out[256];
    while(wscanf(L"%511ls",id)==1) {
        if(hardware(id,out,256)) wprintf(L"%d %ls\n",known(id),out);
        else puts("skip");
    }
}
''',text=True,check=True)
    def classify(s):
        return subprocess.check_output([exe],input=s+'\n',text=True).strip()
    assert classify('USB\\VID_1111&PID_ABCD\\PRIVATE')=='0 VID_1111&PID_ABCD'
    assert classify('USB\\VID_2E1A&PID_0002\\PRIVATE')=='1 VID_2E1A&PID_0002'
    assert classify('USB\\VID_4255&PID_1234\\PRIVATE')=='1 VID_4255&PID_1234'
    assert classify('PCI\\VID_070A&PID_4026\\PRIVATE')=='skip'
    with zipfile.ZipFile(sys.argv[1]) as z:
        counts=[]
        for name in sorted(z.namelist()):
            if not name.endswith('.jsonl'): continue
            rows=[json.loads(line) for line in z.read(name).splitlines()]
            assert rows[-1]['complete'] is False
            count=0
            for row in rows:
                for d in row.get('usb',[]):
                    key='USB\\VID_%04X&PID_%04X\\PRIVATE'%(d['vid'],d['pid'])
                    assert classify(key)=='1 VID_070A&PID_4026'
                    assert not d['app'] and d['interfaces']==[[0,8,6]]
                    count+=1
            counts.append(count)
        assert counts==[0,1,2,2],counts
        print('Storage snapshots recognized per run:',counts)
