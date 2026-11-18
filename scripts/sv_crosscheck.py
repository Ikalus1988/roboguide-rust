# -*- coding: utf-8 -*-
"""Crosscheck .sv binary parse vs kconvars text output, leaf-by-leaf."""
import importlib.util, struct, sys, re, os
sp = importlib.util.spec_from_file_location('sv_probe', os.path.join(os.path.dirname(os.path.abspath(__file__)), 'sv_probe.py'))
m = importlib.util.module_from_spec(sp); sp.loader.exec_module(m)
sw = importlib.util.spec_from_file_location('sv_walk', os.path.join(os.path.dirname(os.path.abspath(__file__)), 'sv_walk.py'))
w = importlib.util.module_from_spec(sw); sw.loader.exec_module(w)

def flatten(prefix, obj, out):
    if isinstance(obj, dict):
        for k, v in obj.items():
            flatten(prefix + '.' + k if prefix else k, v, out)
    elif isinstance(obj, list) and obj and isinstance(obj[0], dict):
        for i, v in enumerate(obj):
            flatten(f'{prefix}[{i+1}]', v, out)
    elif isinstance(obj, list):
        for i, v in enumerate(obj):
            out[f'{prefix}[{i+1}]'] = v
    else:
        out[prefix] = obj

def parse_kconvars(path):
    """Parse kconvars text: 'Field: $A[1].$B ... = value' and array entries."""
    text = open(path, 'rb').read().decode('gbk', 'replace')
    vals = {}
    cur = None
    for line in text.splitlines():
        mm = re.match(r'\s*Field:\s+(\S+)\s+(.*)', line)
        if mm:
            name, rest = mm.group(1), mm.group(2)
            em = re.search(r'=\s*(.*)$', rest)
            if em:
                v = em.group(1).strip()
                if v.startswith("'") and v.endswith("'"):
                    v = v[1:-1]
                vals[name] = v
                cur = None
            else:
                cur = name
                vals.setdefault(cur, {})
            continue
        am = re.match(r'\s*\[(\d+)\]\s*=\s*(.*)$', line)
        if am and cur:
            v = am.group(2).strip()
            if v.startswith("'") and v.endswith("'"):
                v = v[1:-1]
            if isinstance(vals.get(cur), dict):
                vals[cur][int(am.group(1))] = v
    # normalize dicts to indexed strings
    for k, v in list(vals.items()):
        if isinstance(v, dict):
            vals[k] = {f'{k}[{i}]': x for i, x in v.items()}
    flat = {}
    for k, v in vals.items():
        if isinstance(v, dict):
            flat.update(v)
        else:
            flat[k] = v
    return flat

def norm(v):
    if isinstance(v, bool):
        return 'TRUE' if v else 'FALSE'
    if isinstance(v, float):
        return f'{v:.6e}'
    return str(v)

def norm_txt(s):
    s = s.strip()
    if re.match(r'^-?\d+$', s):
        return str(int(s))
    try:
        f = float(s.replace('e', 'e'))
        return f'{f:.6e}'
    except ValueError:
        return s

def main():
    sv_path, txt_path = sys.argv[1], sys.argv[2]
    buf = m.load_sv(sv_path)
    types = m.parse_schema(buf)
    by_id = {t['id']: t for t in types}
    for t in types:
        nf = []
        for f in t['fields']:
            if isinstance(f[3], tuple):
                f = (f[0], f[1], f[2], ('struct', f[3][1], by_id.get(f[3][1])), f[4])
            nf.append(f)
        t['fields'] = nf
    recs = w.walk(buf, types)
    ours = {}
    for r in recs:
        if 'value' in r:
            ours[r['name']] = r['value']
        elif 'values' in r:
            for i, v in enumerate(r['values']):
                ours[f"{r['name']}[{i+1}]"] = v
        else:
            single = r.get('b') in (0x11, 0x12, 0x13)
            for i, inst in enumerate(r.get('instances', [])):
                flat_i = {}
                flatten('', inst, flat_i)
                for k, v in flat_i.items():
                    if single:
                        key = r['name'] + (k if k.startswith('.') else '.' + k if k else '')
                    else:
                        key = f"{r['name']}[{i+1}]" + (k if k.startswith('.') else '.' + k if k else '')
                    ours[key] = v
    oracle = parse_kconvars(txt_path)
    # compare on oracle keys
    match = miss = mismatch = 0
    shown = 0
    show_limit = 10 if '--quiet' not in sys.argv else 0
    import collections as _c
    miss_groups = _c.Counter()
    diff_groups = _c.Counter()
    for k, tv in oracle.items():
        ov = ours.get(k)
        if ov is None:
            miss += 1
            miss_groups[k.split('.')[0].split('[')[0]] += 1
            if shown < show_limit:
                print(f'MISSING {k} (oracle={tv})')
                shown += 1
            continue
        a, b = norm(ov), norm_txt(tv)
        ok = a == b
        if not ok and b == 'Uninitialized':
            if isinstance(ov, int) and ov in (2147483647, 32767, -2147483648):
                ok = True
            elif isinstance(ov, float) and (ov != ov):  # NaN
                ok = True
        if not ok:
            try:
                ok = abs(float(a) - float(b)) / max(1e-9, abs(float(b))) < 1e-4
            except (ValueError, OverflowError):
                ok = a == b
        if ok:
            match += 1
        else:
            mismatch += 1
            diff_groups[k.split('.')[0].split('[')[0]] += 1
            if shown < show_limit:
                print(f'DIFF {k}: ours={a} oracle={b}')
                shown += 1
    print(f'oracle-leaves={len(oracle)} match={match} diff={mismatch} missing={miss}')
    print('MISSING groups:', miss_groups.most_common(15))
    print('DIFF groups:', diff_groups.most_common(15))
    # keys we have that oracle lacks (informational)
    extra = [k for k in ours if k not in oracle and not k.startswith('$$')]
    print(f'ours-only={len(extra)} (sample: {extra[:5]})')

if __name__ == '__main__':
    main()
