"""Build an Apple silicon or Windows x64 kit plus the source needed to compile the tester."""
from pathlib import Path
from subprocess import check_call,check_output
from tempfile import TemporaryDirectory
from shutil import copy2
import os, platform, zipfile, sys

here=Path(__file__).resolve().parent
root=here.parents[1]
out=Path(sys.argv[1]).resolve()
out.mkdir(parents=True,exist_ok=True)
os.chdir(here)
windows = '--windows' in sys.argv[2:]
target = ['--target', 'x86_64-pc-windows-gnu'] if windows else []
if not windows and (platform.system(),platform.machine())!=('Darwin','arm64'):
    raise SystemExit("Build on Apple silicon macOS")
check_call(['cargo','build','--release','--locked', *target],env={**os.environ,'RUSTFLAGS':f'--remap-path-prefix={Path.home()}=/local'})

def pack(folder):
    with zipfile.ZipFile(out/(folder.name+".zip"),"w",zipfile.ZIP_DEFLATED) as z:
        for p in sorted(folder.rglob("*")):
            if p.is_file():
                z.write(p,p.relative_to(folder.parent))

with TemporaryDirectory() as tmp:
    kit=Path(tmp)/("X4-v4-Windows" if windows else "X4-Check-Mac")
    src=Path(tmp)/("X4-v4-Source" if windows else "X4-Check-Source")
    for folder in [kit,src]:
        folder.mkdir()
        copy2(root/'LICENSE',folder/'LICENSE.txt')
        copy2('README.md',folder/'Read Me.txt')
    if windows:
        guide=Path('README.md').read_text().split('## Apple silicon Mac')[0].rstrip()
        (kit/'Read Me.txt').write_bytes((guide+'\n').replace('\n','\r\n').encode('utf-8'))
        support=kit/'Support'
        support.mkdir()
        copy2('target/x86_64-pc-windows-gnu/release/x4check.exe',support)
        gcc='x86_64-w64-mingw32-gcc'
        obj=Path(tmp)/'guide.o'
        rc=['x86_64-w64-mingw32-windres','-J','rc','-O','coff']
        if sys.platform=='darwin':
            # macOS can strip loader paths when windres invokes a shell.
            pre=Path(tmp)/'guide.i'
            check_call([gcc,'-E','-DRC_INVOKED','-x','c','guide.rc','-o',pre])
            check_call([*rc,'--preprocessor=cat',pre,obj])
        else:
            check_call([*rc,'guide.rc',obj])
        check_call([gcc,'-std=c11','-Wall','-Wextra','-Werror','-mwindows','-municode',
                    '-Os','-s','guide.c',obj,'-o',kit/'Start X4 Check.exe',
                    '-lsetupapi','-lcfgmgr32','-lshell32'])
    else:
        binary=kit/'x4check'
        copy2('target/release/x4check',binary)
        copy2('Run X4 Check.command',kit)
        check_call(['codesign','--force','--sign','-',str(binary)])
        check_call(['codesign','--verify','--strict',str(binary)])
    packages=check_output(['cargo','tree','--locked','-e','normal','--prefix','none',*target],text=True)
    registry=Path(os.environ.get('CARGO_HOME',Path.home()/'.cargo'))/'registry/src'
    for name,version in sorted({tuple(line.split()[:2]) for line in packages.splitlines()}):
        if name in ['link','proto','x4check']:
            continue
        d=next(registry.glob('*/'+name+'-'+version[1:]))
        licenses=[p for p in d.iterdir() if p.is_file() and p.name.upper().startswith(('NOTICE','LICENSE','COPYING'))]
        if not licenses:
            raise RuntimeError(name)
        dest=kit/'Licenses'/d.name
        dest.mkdir(parents=True)
        for p in licenses:
            copy2(p,dest)
    files=check_output(['git','ls-files','crates/link','crates/proto'],cwd=root,text=True)
    for path in files.splitlines()+['Cargo.toml','tools/x4check/Cargo.toml','tools/x4check/Cargo.lock','tools/x4check/src/main.rs','tools/x4check/guide.c','tools/x4check/usbwatch.h','tools/x4check/usbids.h','tools/x4check/driver_state.h','tools/x4check/driver_test.c','tools/x4check/replay.py','tools/x4check/guide.rc','tools/x4check/Run X4 Check.cmd','tools/x4check/README.md','tools/x4check/package.py']:
        dst=src/path
        dst.parent.mkdir(parents=True,exist_ok=True)
        copy2(root/path,dst)
    pack(kit)
    pack(src)
