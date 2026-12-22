# Compiles genie.hlsl with the compiler that comes with Windows
import ctypes as c, os
d = os.path.dirname(os.path.abspath(__file__))
src = open(os.path.join(d, 'genie.hlsl'), 'rb').read()
dll = c.WinDLL('d3dcompiler_47.dll')
def blob(p):
    vt = c.cast(c.cast(p, c.POINTER(c.c_void_p))[0], c.POINTER(c.c_void_p))
    ptr = c.WINFUNCTYPE(c.c_void_p, c.c_void_p)(vt[3])(p)
    n = c.WINFUNCTYPE(c.c_size_t, c.c_void_p)(vt[4])(p)
    return c.string_at(ptr, n)
for f, t in (('vs', 'vs_4_0'), ('ps', 'ps_4_0')):
    out, err = c.c_void_p(), c.c_void_p()
    r = dll.D3DCompile(src, c.c_size_t(len(src)), None, None, None, f.encode(), t.encode(), 1 << 15, 0, c.byref(out), c.byref(err))
    if r: raise SystemExit(blob(err).decode())
    open(os.path.join(d, f'genie_{f}.cso'), 'wb').write(blob(out))
