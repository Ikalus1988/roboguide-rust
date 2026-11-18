# -*- coding: utf-8 -*-
"""Full .sv walker: records -> structured values, crosscheck vs kconvars text.

Record after 8B sentinel: 9B header area
  struct-ref (b=0x31): 5B prefix | count u16be | size u16be | count*size payload
  scalar:              5B prefix | value 4B (i32be/f32be/bool)
Instance payload fields in schema order:
  scalar       -> 4B
  array        -> <u16be cnt> <u16be width> <cnt*width>
  nested struct -> probe: likely <u16be cnt> <u16be size> <cnt*size>
"""
import struct
import sys
import re
import importlib.util
import os
_spec = importlib.util.spec_from_file_location('sv_probe', os.path.join(os.path.dirname(os.path.abspath(__file__)), 'sv_probe.py'))
_mod = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_mod)
load_sv, cstr_at, parse_schema = _mod.load_sv, _mod.cstr_at, _mod.parse_schema


def dec(kind, raw):
    if isinstance(kind, tuple):
        return None
    if kind == 0x10:
        return struct.unpack('>i', raw)[0]
    if kind == 0x11:
        return struct.unpack('>f', raw)[0]
    if kind == 0x12:
        return struct.unpack('>i', raw)[0] != 0
    return raw.hex()


def parse_instance(buf, p, t, depth=0):
    """Decode one instance of type t starting at p; return (dict, new_p) or (None, p)."""
    inst = {}
    for (fname, attr, fb_, ftype, count) in t['fields']:
        if isinstance(ftype, tuple):
            # nested struct array: header cnt u16be, size u16be
            if p + 4 > len(buf):
                return None, p
            cnt, size = struct.unpack('>HH', buf[p:p + 4])
            p += 4
            if size > 4096 or cnt > 64:
                return None, p
            sub_t = ftype[2]  # filled by caller via types_by_id
            subs = []
            for _ in range(cnt):
                d, np_ = parse_instance(buf, p, sub_t, depth + 1)
                if d is None:
                    return None, p
                subs.append(d)
                p = np_
            inst[fname] = subs
        elif fb_ == 0x1f or (isinstance(ftype, int) and ftype == 37 and count is None and fb_ == 31):
            # STRING: <maxlen:u8> <len:u8> <content, maxlen+1 rounded up to even>
            maxlen = ftype if isinstance(ftype, int) else 37
            width = 2 + ((maxlen + 2) & ~1)  # 2 + roundup(maxlen+1, 2)
            if p + width > len(buf):
                return None, p
            clen = buf[p + 1]
            content = buf[p + 2:p + width]
            if clen > maxlen:  # 0xFF len byte = Uninitialized sentinel
                inst[fname] = 'Uninitialized'
            else:
                inst[fname] = content[:clen].decode('gbk', 'replace')
            p += width
        elif count is not None:
            if p + 4 > len(buf):
                return None, p
            acnt, width = struct.unpack('>HH', buf[p:p + 4])
            p += 4
            if acnt > 4096 or width not in (1, 2, 4, 8):
                return None, p
            need = acnt * width
            if p + need > len(buf):
                return None, p
            vals = []
            for k in range(acnt):
                raw = buf[p + k * width:p + (k + 1) * width]
                if width == 4:
                    vals.append(dec(ftype, raw))
                elif width == 2:
                    vals.append(struct.unpack('>h', raw)[0])
                else:
                    vals.append(raw.hex())
            inst[fname] = vals
            p += need
        else:
            width = {23: 2, 24: 1}.get(ftype, 4)
            if p + width > len(buf):
                return None, p
            raw = buf[p:p + width]
            if ftype == 23:
                inst[fname] = struct.unpack('>h', raw)[0]
            elif ftype == 24:
                inst[fname] = raw[0]
            else:
                inst[fname] = dec(ftype, raw)
            p += width
    return inst, p


def pick_type(by_id, c, recname):
    cands = by_id.get(c, [])
    if not cands:
        return None
    if len(cands) == 1:
        return cands[0]
    want = recname.lstrip('$') + '_T'
    for t in cands:
        if t['name'] == want or t['name'].startswith(recname.lstrip('$')[:6]):
            return t
    return cands[0]


def walk(buf, types):
    by_id = {}
    for t in types:
        by_id.setdefault(t['id'], []).append(t)
    # patch nested struct refs with actual type objects (first candidate)
    for t in types:
        new_fields = []
        for f in t['fields']:
            if isinstance(f[3], tuple):
                cands = by_id.get(f[3][1], [])
                f = (f[0], f[1], f[2], ('struct', f[3][1], cands[0] if cands else None), f[4])
            new_fields.append(f)
        t['fields'] = new_fields
    records = []
    off = buf.find(bytes([0xFC]))
    while off != -1 and off < len(buf) - 20:
        name, p = cstr_at(buf, off + 1)
        if not re.match(r'^\$[A-Z0-9_$]{1,40}$', name):
            off = buf.find(bytes([0xFC]), off + 1)
            continue
        b, c = buf[p], buf[p + 1]
        p += 2
        p += 8  # sentinel
        rec = {'name': name, 'b': b, 'c': c}
        if b in (0x31, 0x32, 0x33):  # struct array: 5B prefix | cnt u16 | size u16
            p += 5
            cnt, size = struct.unpack('>HH', buf[p:p + 4])
            p += 4
            t = pick_type(by_id, c, name)
            if t is None:
                off = buf.find(bytes([0xFC]), off + 1)
                continue
            rec['type'] = t['name']
            rec['count'] = cnt
            rec['inst_size'] = size
            insts = []
            ok = True
            base = p
            for i in range(cnt):
                d, np_ = parse_instance(buf, base + i * size if size else p, t)
                if d is None:
                    ok = False
                    break
                insts.append(d)
            p = base + cnt * size if size else p
            rec['instances'] = insts
            rec['ok'] = ok
            records.append(rec)
            off = buf.find(bytes([0xFC]), p if ok else off + 1)
        elif b in (0x11, 0x12, 0x13):  # single struct: 5B prefix then instance
            p += 5
            t = pick_type(by_id, c, name)
            if t is None:
                off = buf.find(bytes([0xFC]), off + 1)
                continue
            d, p = parse_instance(buf, p, t)
            rec['type'] = t['name']
            rec['instances'] = [d] if d else []
            rec['ok'] = d is not None
            rec['count'] = 1
            records.append(rec)
            off = buf.find(bytes([0xFC]), p if d else off + 1)
        elif b == 0x20:  # scalar array: 5B prefix | cnt u16 | width u16
            p += 5
            cnt, width = struct.unpack('>HH', buf[p:p + 4])
            p += 4
            vals = []
            for k in range(cnt):
                raw = buf[p + k * width:p + (k + 1) * width]
                if width == 4:
                    vals.append(dec(c, raw))
                elif width == 2:
                    vals.append(struct.unpack('>h', raw)[0])
                else:
                    vals.append(raw.hex())
            p += cnt * width
            rec['values'] = vals
            rec['count'] = cnt
            records.append(rec)
            off = buf.find(bytes([0xFC]), p)
        elif b == 0x3f:  # string array: 5B prefix | cnt u16 | elsize u16
            p += 5
            cnt, elsize = struct.unpack('>HH', buf[p:p + 4])
            p += 4
            vals = []
            for k in range(cnt):
                q = p + k * elsize
                clen = buf[q + 1] if q + 1 < len(buf) else 0
                content = buf[q + 2:q + elsize]
                if clen > 253:  # 0xFF sentinel
                    vals.append('Uninitialized')
                else:
                    vals.append(content[:clen].decode('gbk', 'replace'))
            p += cnt * elsize
            rec['values'] = vals
            rec['count'] = cnt
            records.append(rec)
            off = buf.find(bytes([0xFC]), p)
        elif b == 0x1f:  # single string: 5B prefix | <maxlen:u8> <len:u8> <content>
            p += 5
            maxlen = c
            clen = buf[p + 1]
            content = buf[p + 2:p + 2 + maxlen + 1]
            if clen > maxlen:
                rec['value'] = 'Uninitialized'
            else:
                rec['value'] = content[:clen].decode('gbk', 'replace')
            p += 2 + maxlen + 1
            records.append(rec)
            off = buf.find(bytes([0xFC]), p)
        elif b == 0x00:  # scalar: 5B prefix | value 4B
            p += 5
            rec['value'] = dec(c, buf[p:p + 4])
            p += 4
            records.append(rec)
            off = buf.find(bytes([0xFC]), p)
        else:
            off = buf.find(bytes([0xFC]), off + 1)
    return records


def main():
    path = sys.argv[1]
    buf = load_sv(path)
    types = parse_schema(buf)
    recs = walk(buf, types)
    print(f'{path}: {len(recs)} records')
    for r in recs:
        if 'value' in r:
            print(f"  {r['name']} = {r['value']}")
        else:
            print(f"  {r['name']} : {r.get('type')} x{r.get('count')} size={r.get('inst_size')} ok={r.get('ok')}")
            for i, inst in enumerate(r.get('instances', [])[:4]):
                for k, v in list(inst.items())[:12]:
                    vs = str(v)
                    if len(vs) > 100:
                        vs = vs[:100] + '...'
                    print(f'      [{i+1}].{k} = {vs}')

if __name__ == '__main__':
    main()
