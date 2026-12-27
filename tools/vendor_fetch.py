#!/usr/bin/env python3
"""把 cargo 下载的 .crate 解包成 registry/src 形式（沙盒不允许 utime，需跳过 mtime）。
配合 cargo fetch 循环调用，直到所有依赖 .crate 下载完毕。
用法：python3 tools/vendor_fetch.py <cache_dir> <src_root>
"""
import os, sys, glob, tarfile, shutil

def unpack(cache, src_root):
    n = 0
    for p in glob.glob(os.path.join(cache, '*.crate')):
        name = os.path.basename(p)[:-6]  # pkg-ver
        # 从 .crate 内首个路径段取真实名
        with tarfile.open(p) as t:
            members = t.getmembers()
            top = members[0].name.split('/')[0] if members else name
            dest = os.path.join(src_root, top)
            ok = os.path.join(dest, '.cargo-ok')
            if os.path.exists(ok):
                continue
            os.makedirs(dest, exist_ok=True)
            for m in members:
                if not (m.isfile() or m.isdir()):
                    continue
                rel = m.name.split('/', 1)[1] if '/' in m.name else ''
                if not rel:
                    continue
                out = os.path.join(dest, rel)
                if m.isdir():
                    os.makedirs(out, exist_ok=True)
                else:
                    os.makedirs(os.path.dirname(out), exist_ok=True)
                    with open(out, 'wb') as f:
                        f.write(t.extractfile(m).read())
            open(ok, 'w').write('{"v":1}')
            n += 1
    return n

if __name__ == '__main__':
    print('unpacked', unpack(sys.argv[1], sys.argv[2]), 'crates')
