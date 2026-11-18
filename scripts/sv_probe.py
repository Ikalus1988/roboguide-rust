# -*- coding: utf-8 -*-
"""FANUC .sv binary format probe: schema + data section walker.

Layout hypotheses under test:
  container: FE EF 00 01 | u32be declared_size | LZSS stream  (same as .tp)
  schema:    0xFB <TYPE_NAME> NUL ...  = type definition (struct)
             0x24 $FIELD NUL <x> <flags> <type> [<count u16be>] = field def
               flags: 0x00 scalar, 0x20 array
               type:  0x10 INTEGER, 0x11 REAL, 0x12 BOOLEAN, 0x17 STRING?, 0x31 struct-ref
  data:      0xFC 0x24 [0x24] <NAME> NUL <typecode> [<typeid>] <sentinel 8B> <payload>
               struct-array: <5B unk> <count u16be> <inst_size u16be> then N instances
                 instance fields in schema order:
                   scalar = 4 raw bytes (i32be / f32be / bool-as-int)
                   array  = <u16be count> <u16be width> <count*width bytes>
"""
import struct
import sys
import re

def decompress_lzss(stream, declared_size):
    WIN = 4096
    window = bytearray(WIN)
    out = bytearray(declared_size)
    r = 4078; p = 0; written = 0
    while written < declared_size:
        flags = stream[p]; p += 1
        for bit in range(8):
            if written >= declared_size: break
            if flags & (1 << bit):
                c = stream[p]; p += 1
                out[written] = c; written += 1
                window[r] = c; r = (r + 1) & (WIN - 1)
            else:
                pos = stream[p] | ((stream[p + 1] & 0xf0) << 4)
                ln = (stream[p + 1] & 0x0f) + 3
                p += 2
                for k in range(ln):
                    if written >= declared_size: break
                    c = window[(pos + k) & (WIN - 1)]
                    out[written] = c; written += 1
                    window[r] = c; r = (r + 1) & (WIN - 1)
    return bytes(out)

def load_sv(path):
    buf = open(path, 'rb').read()
    if buf[:4] == b'\xfe\xef\x00\x01':
        declared = struct.unpack('>I', buf[4:8])[0]
        return decompress_lzss(buf[8:], declared)
    return buf

def cstr_at(buf, off):
    end = buf.index(0, off) if 0 in buf[off:off+64] else off + 64
    return buf[off:end].decode('gbk', 'replace'), end + 1

def parse_schema(buf):
    """Walk schema: 0xFB type records anchored by nfields, then field defs.

    type record:  0xFB NAME NUL 0x11 <id:u8> <unk:u8> <unk16:u16be> <nfields:u8>
    field def:    NAME NUL <attr:u8> <b:u8> <c:u8> [<count:u16be>]
                  b==0x31 -> struct-ref, c=typeid, count follows
                  b&0x20  -> array, c=elemtype, count follows
                  else    -> scalar, c=type (0x10 INT, 0x11 REAL, 0x12 BOOL, 0x17 STR)
    Stray bytes between records are skipped (record separator noise).
    """
    types = []
    # find first type record
    i = buf.find(b'\xfb')
    while i != -1:
        name, nxt = cstr_at(buf, i + 1)
        if not re.match(r'^[A-Z][A-Z0-9_]{1,40}$', name) or nxt >= len(buf) or buf[nxt] not in (0x11, 0x12, 0x13):
            i = buf.find(b'\xfb', i + 1)
            continue
        tid = buf[nxt + 1]
        nfields = buf[nxt + 5]
        p = nxt + 6
        fields = []
        for _ in range(nfields):
            # skip stray bytes until a plausible field name starting with $
            while p < len(buf) and buf[p] != ord('$'):
                p += 1
            fname, p = cstr_at(buf, p)
            attr, b_, c_ = buf[p], buf[p + 1], buf[p + 2]
            p += 3
            count = None
            ftype = c_
            if b_ == 0x31:
                ftype = ('struct', c_)
                count = struct.unpack('>H', buf[p:p + 2])[0]
                p += 2
            elif b_ & 0x20:
                count = struct.unpack('>H', buf[p:p + 2])[0]
                p += 2
            fields.append((fname, attr, b_, ftype, count))
        types.append({'name': name, 'id': tid, 'nfields': nfields, 'fields': fields})
        i = buf.find(b'\xfb', p)
    return types

def main():
    path = sys.argv[1]
    buf = load_sv(path)
    print('decompressed size:', len(buf))
    types = parse_schema(buf)
    print('type defs:', len(types))
    for t in types:
        print(f"  {t['name']} id={t['id']} nfields={t['nfields']} parsed={len(t['fields'])}")
        for f in t['fields']:
            print('    ', f)

if __name__ == '__main__':
    main()
