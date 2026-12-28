use std::sync::Mutex;

use rayon::prelude::*;

pub const TY_ANY: u8 = 0;
pub const TY_UNKNOWN: u8 = 1;
pub const TY_NEVER: u8 = 2;
pub const TY_VOID: u8 = 3;
pub const TY_UNDEFINED: u8 = 4;
pub const TY_NULL: u8 = 5;
pub const TY_BOOL: u8 = 6;
pub const TY_NUMBER: u8 = 7;
pub const TY_STRING: u8 = 8;
pub const TY_SYMBOL: u8 = 9;
pub const TY_BIGINT: u8 = 10;
pub const TY_NUM_LIT: u8 = 11;
pub const TY_STR_LIT: u8 = 12;
pub const TY_BOOL_LIT: u8 = 13;
pub const TY_OBJECT: u8 = 14;
pub const TY_FUNCTION: u8 = 15;
pub const TY_TUPLE: u8 = 16;
pub const TY_ARRAY: u8 = 17;
pub const TY_UNION: u8 = 18;
pub const TY_INTERSECTION: u8 = 19;
pub const TY_TYPE_PARAM: u8 = 20;
pub const TY_GENERIC_REF: u8 = 21;
pub const TY_RECURSIVE: u8 = 22;
pub const TY_CONDITIONAL: u8 = 23;

pub const ID_ANY: u32 = 0;
pub const ID_UNKNOWN: u32 = 1;
pub const ID_NEVER: u32 = 2;
pub const ID_VOID: u32 = 3;
pub const ID_UNDEFINED: u32 = 4;
pub const ID_NULL: u32 = 5;
pub const ID_BOOL: u32 = 6;
pub const ID_NUMBER: u32 = 7;
pub const ID_STRING: u32 = 8;
pub const ID_SYMBOL: u32 = 9;
pub const ID_BIGINT: u32 = 10;

pub const PROP_OPTIONAL: u32 = 1 << 0;
pub const PROP_READONLY: u32 = 1 << 1;
pub const PARAM_OPTIONAL: u32 = 1 << 0;
pub const PARAM_REST: u32 = 1 << 1;

pub const REL_UNKNOWN: u8 = 0;
pub const REL_TRUE: u8 = 1;
pub const REL_FALSE: u8 = 2;

pub const NONE_ID: u32 = 0xFFFF_FFFF;
pub const MAX_DEPTH: u32 = 48;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TypeEntry {
    pub tag: u8,
    pub flags: u8,
    pub aux: u16,
    pub a: u32,
    pub b: u32,
    pub c: u32,
    pub d: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PropEntry {
    pub name_id: u32,
    pub ty: u32,
    pub flags: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ParamEntry {
    pub ty: u32,
    pub flags: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GenericDef {
    pub id: u32,
    pub param_count: u32,
    pub body: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SubtypeQuery {
    pub source: u32,
    pub target: u32,
    pub file_idx: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FileSlice {
    pub start: u32,
    pub len: u32,
}

pub struct InternTable {
    pub buckets: Vec<u32>,
    pub next: Vec<u32>,
    pub hashes: Vec<u64>,
    pub mask: u64,
    pub count: u64,
}

impl InternTable {
    pub fn with_capacity(cap_pow2: usize) -> Self {
        let cap = cap_pow2.max(64);
        Self {
            buckets: vec![NONE_ID; cap],
            next: Vec::with_capacity(cap / 2),
            hashes: Vec::with_capacity(cap / 2),
            mask: (cap - 1) as u64,
            count: 0,
        }
    }

    fn rehash(&mut self) {
        let new_cap = ((self.mask + 1) * 2) as usize;
        let new_mask = (new_cap - 1) as u64;
        let mut new_buckets = vec![NONE_ID; new_cap];
        for id in 0..self.hashes.len() {
            let b = (self.hashes[id] & new_mask) as usize;
            self.next[id] = new_buckets[b];
            new_buckets[b] = id as u32;
        }
        self.buckets = new_buckets;
        self.mask = new_mask;
    }
}

pub struct RelCache {
    pub keys: Vec<u64>,
    pub vals: Vec<u8>,
    pub mask: u64,
    pub len: u64,
    pub hits: u64,
    pub misses: u64,
}

#[inline]
fn mix_u64(x: u64) -> u64 {
    let z = x.wrapping_add(0x9e3779b97f4a7c15);
    let z1 = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    let z2 = (z1 ^ (z1 >> 27)).wrapping_mul(0x94d049bb133111eb);
    z2 ^ (z2 >> 31)
}

#[inline]
fn fnv_mix(h: u64, v: u64) -> u64 {
    (h ^ v).wrapping_mul(0x100000001b3)
}

#[inline]
fn pack_pair(s: u32, t: u32) -> u64 {
    (((s as u64) << 32) | (t as u64)).wrapping_add(1)
}

impl RelCache {
    pub fn with_capacity(cap_pow2: usize) -> Self {
        let cap = cap_pow2.max(256);
        Self {
            keys: vec![0u64; cap],
            vals: vec![REL_UNKNOWN; cap],
            mask: (cap - 1) as u64,
            len: 0,
            hits: 0,
            misses: 0,
        }
    }

    #[inline]
    pub fn get(&mut self, s: u32, t: u32) -> u8 {
        let key = pack_pair(s, t);
        let mut slot = (mix_u64(key) & self.mask) as usize;
        loop {
            let k = self.keys[slot];
            if k == 0 {
                self.misses += 1;
                return REL_UNKNOWN;
            }
            if k == key {
                self.hits += 1;
                return self.vals[slot];
            }
            slot = ((slot as u64 + 1) & self.mask) as usize;
        }
    }

    fn grow(&mut self) {
        let new_cap = ((self.mask + 1) * 2) as usize;
        let new_mask = (new_cap - 1) as u64;
        let mut new_keys = vec![0u64; new_cap];
        let mut new_vals = vec![REL_UNKNOWN; new_cap];
        for i in 0..self.keys.len() {
            let k = self.keys[i];
            if k != 0 {
                let v = self.vals[i];
                let mut slot = (mix_u64(k) & new_mask) as usize;
                while new_keys[slot] != 0 {
                    slot = ((slot as u64 + 1) & new_mask) as usize;
                }
                new_keys[slot] = k;
                new_vals[slot] = v;
            }
        }
        self.keys = new_keys;
        self.vals = new_vals;
        self.mask = new_mask;
    }

    #[inline]
    pub fn set(&mut self, s: u32, t: u32, val: u8) {
        if (self.len + 1) * 10 >= (self.mask + 1) * 6 {
            self.grow();
        }
        let key = pack_pair(s, t);
        let mut slot = (mix_u64(key) & self.mask) as usize;
        loop {
            let k = self.keys[slot];
            if k == 0 {
                self.keys[slot] = key;
                self.vals[slot] = val;
                self.len += 1;
                return;
            }
            if k == key {
                self.vals[slot] = val;
                return;
            }
            slot = ((slot as u64 + 1) & self.mask) as usize;
        }
    }
}

pub struct SharedTypeGraph {
    pub types: Vec<TypeEntry>,
    pub props: Vec<PropEntry>,
    pub params: Vec<ParamEntry>,
    pub members: Vec<u32>,
    pub defs: Vec<GenericDef>,
    pub intern: InternTable,
    pub queries: Vec<SubtypeQuery>,
    pub files: Vec<FileSlice>,
}

fn hash_type_entry(
    e: TypeEntry,
    props: &[PropEntry],
    params: &[ParamEntry],
    members: &[u32],
) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    h = fnv_mix(h, (e.tag as u64) | ((e.flags as u64) << 8) | ((e.aux as u64) << 16));
    match e.tag {
        TY_OBJECT => {
            h = fnv_mix(h, e.c as u64);
            let start = e.a as usize;
            let len = e.b as usize;
            h = fnv_mix(h, len as u64);
            for i in 0..len {
                let p = props[start + i];
                h = fnv_mix(h, (p.name_id as u64) | ((p.flags as u64) << 32));
                h = fnv_mix(h, p.ty as u64);
            }
            h
        }
        TY_FUNCTION => {
            h = fnv_mix(h, e.c as u64);
            let start = e.a as usize;
            let len = e.b as usize;
            h = fnv_mix(h, len as u64);
            for i in 0..len {
                let p = params[start + i];
                h = fnv_mix(h, (p.ty as u64) | ((p.flags as u64) << 32));
            }
            h
        }
        TY_TUPLE | TY_UNION | TY_INTERSECTION => {
            let start = e.a as usize;
            let len = e.b as usize;
            h = fnv_mix(h, len as u64);
            for i in 0..len {
                h = fnv_mix(h, members[start + i] as u64);
            }
            h
        }
        TY_GENERIC_REF => {
            h = fnv_mix(h, e.a as u64);
            let start = e.b as usize;
            let len = e.c as usize;
            h = fnv_mix(h, len as u64);
            for i in 0..len {
                h = fnv_mix(h, members[start + i] as u64);
            }
            h
        }
        _ => {
            h = fnv_mix(h, e.a as u64);
            h = fnv_mix(h, e.b as u64);
            h = fnv_mix(h, e.c as u64);
            fnv_mix(h, e.d as u64)
        }
    }
}

fn entries_structurally_eq(
    x: TypeEntry,
    y: TypeEntry,
    props: &[PropEntry],
    params: &[ParamEntry],
    members: &[u32],
) -> bool {
    if x.tag != y.tag || x.flags != y.flags || x.aux != y.aux {
        return false;
    }
    match x.tag {
        TY_OBJECT => {
            if x.b != y.b || x.c != y.c {
                return false;
            }
            let n = x.b as usize;
            props[x.a as usize..x.a as usize + n] == props[y.a as usize..y.a as usize + n]
        }
        TY_FUNCTION => {
            if x.b != y.b || x.c != y.c {
                return false;
            }
            let n = x.b as usize;
            params[x.a as usize..x.a as usize + n] == params[y.a as usize..y.a as usize + n]
        }
        TY_TUPLE | TY_UNION | TY_INTERSECTION => {
            if x.b != y.b {
                return false;
            }
            let n = x.b as usize;
            members[x.a as usize..x.a as usize + n] == members[y.a as usize..y.a as usize + n]
        }
        TY_GENERIC_REF => {
            if x.a != y.a || x.c != y.c {
                return false;
            }
            let n = x.c as usize;
            members[x.b as usize..x.b as usize + n] == members[y.b as usize..y.b as usize + n]
        }
        _ => x.a == y.a && x.b == y.b && x.c == y.c && x.d == y.d,
    }
}

impl SharedTypeGraph {
    pub fn new() -> Self {
        let mut g = Self {
            types: Vec::with_capacity(16384),
            props: Vec::with_capacity(65536),
            params: Vec::with_capacity(16384),
            members: Vec::with_capacity(32768),
            defs: Vec::with_capacity(256),
            intern: InternTable::with_capacity(32768),
            queries: Vec::with_capacity(65536),
            files: Vec::with_capacity(256),
        };
        for tag in 0..11u8 {
            let _ = g.intern_entry(TypeEntry {
                tag,
                flags: 0,
                aux: 0,
                a: 0,
                b: 0,
                c: 0,
                d: 0,
            });
        }
        g
    }

    pub fn intern_entry(&mut self, entry: TypeEntry) -> u32 {
        let h = hash_type_entry(entry, &self.props, &self.params, &self.members);
        let mut b = (h & self.intern.mask) as usize;
        let mut cur = self.intern.buckets[b];
        while cur != NONE_ID {
            let idx = cur as usize;
            if self.intern.hashes[idx] == h
                && entries_structurally_eq(
                    self.types[idx],
                    entry,
                    &self.props,
                    &self.params,
                    &self.members,
                )
            {
                return cur;
            }
            cur = self.intern.next[idx];
        }
        if self.intern.count >= (self.intern.mask + 1) {
            self.intern.rehash();
            b = (h & self.intern.mask) as usize;
        }
        let id = self.types.len() as u32;
        self.types.push(entry);
        self.intern.hashes.push(h);
        self.intern.next.push(self.intern.buckets[b]);
        self.intern.buckets[b] = id;
        self.intern.count += 1;
        id
    }

    pub fn mk_num_lit(&mut self, v: u32) -> u32 {
        self.intern_entry(TypeEntry { tag: TY_NUM_LIT, flags: 0, aux: 0, a: v, b: 0, c: 0, d: 0 })
    }

    pub fn mk_str_lit(&mut self, sym: u32) -> u32 {
        self.intern_entry(TypeEntry { tag: TY_STR_LIT, flags: 0, aux: 0, a: sym, b: 0, c: 0, d: 0 })
    }

    pub fn mk_array(&mut self, elem: u32, ro: bool) -> u32 {
        self.intern_entry(TypeEntry {
            tag: TY_ARRAY,
            flags: if ro { 1 } else { 0 },
            aux: 0,
            a: elem,
            b: 0,
            c: 0,
            d: 0,
        })
    }

    pub fn mk_object(&mut self, props_in: &[PropEntry], index_sig: u32) -> u32 {
        let start = self.props.len() as u32;
        let len = props_in.len() as u32;
        self.props.extend_from_slice(props_in);
        for i in 1..props_in.len() {
            let key = self.props[start as usize + i];
            let mut j = i;
            while j > 0 && self.props[start as usize + j - 1].name_id > key.name_id {
                self.props[start as usize + j] = self.props[start as usize + j - 1];
                j -= 1;
            }
            self.props[start as usize + j] = key;
        }
        let entry = TypeEntry { tag: TY_OBJECT, flags: 0, aux: 0, a: start, b: len, c: index_sig, d: 0 };
        let id = self.intern_entry(entry);
        if self.types[id as usize].a != start {
            self.props.truncate(start as usize);
        }
        id
    }

    pub fn mk_function(&mut self, params_in: &[ParamEntry], ret: u32) -> u32 {
        let start = self.params.len() as u32;
        let len = params_in.len() as u32;
        self.params.extend_from_slice(params_in);
        let entry = TypeEntry { tag: TY_FUNCTION, flags: 0, aux: 0, a: start, b: len, c: ret, d: 0 };
        let id = self.intern_entry(entry);
        if self.types[id as usize].a != start {
            self.params.truncate(start as usize);
        }
        id
    }

    pub fn mk_tuple(&mut self, elems: &[u32]) -> u32 {
        let start = self.members.len() as u32;
        self.members.extend_from_slice(elems);
        let entry = TypeEntry { tag: TY_TUPLE, flags: 0, aux: 0, a: start, b: elems.len() as u32, c: 0, d: 0 };
        let id = self.intern_entry(entry);
        if self.types[id as usize].a != start {
            self.members.truncate(start as usize);
        }
        id
    }

    pub fn mk_union(&mut self, members_in: &[u32]) -> u32 {
        let mut tmp = Vec::with_capacity(members_in.len());
        for &m in members_in {
            if m == ID_ANY {
                return ID_ANY;
            }
            if m == ID_UNKNOWN {
                return ID_UNKNOWN;
            }
            if m == ID_NEVER {
                continue;
            }
            let e = self.types[m as usize];
            if e.tag == TY_UNION {
                for k in 0..e.b as usize {
                    tmp.push(self.members[e.a as usize + k]);
                }
            } else {
                tmp.push(m);
            }
        }
        if tmp.is_empty() {
            return ID_NEVER;
        }
        tmp.sort_unstable();
        let start = self.members.len() as u32;
        let mut prev = NONE_ID;
        let mut count = 0u32;
        for v in tmp {
            if v != prev {
                self.members.push(v);
                prev = v;
                count += 1;
            }
        }
        if count == 1 {
            let sole = self.members[start as usize];
            self.members.truncate(start as usize);
            return sole;
        }
        let entry = TypeEntry { tag: TY_UNION, flags: 0, aux: 0, a: start, b: count, c: 0, d: 0 };
        let id = self.intern_entry(entry);
        if self.types[id as usize].a != start {
            self.members.truncate(start as usize);
        }
        id
    }

    pub fn mk_intersection(&mut self, members_in: &[u32]) -> u32 {
        let mut tmp = Vec::with_capacity(members_in.len());
        for &m in members_in {
            if m == ID_NEVER {
                return ID_NEVER;
            }
            if m == ID_UNKNOWN {
                continue;
            }
            let e = self.types[m as usize];
            if e.tag == TY_INTERSECTION {
                for k in 0..e.b as usize {
                    tmp.push(self.members[e.a as usize + k]);
                }
            } else {
                tmp.push(m);
            }
        }
        if tmp.is_empty() {
            return ID_UNKNOWN;
        }
        tmp.sort_unstable();
        let start = self.members.len() as u32;
        let mut prev = NONE_ID;
        let mut count = 0u32;
        for v in tmp {
            if v != prev {
                self.members.push(v);
                prev = v;
                count += 1;
            }
        }
        if count == 1 {
            let sole = self.members[start as usize];
            self.members.truncate(start as usize);
            return sole;
        }
        let entry = TypeEntry { tag: TY_INTERSECTION, flags: 0, aux: 0, a: start, b: count, c: 0, d: 0 };
        let id = self.intern_entry(entry);
        if self.types[id as usize].a != start {
            self.members.truncate(start as usize);
        }
        id
    }

    pub fn mk_type_param(&mut self, idx: u32, constraint: u32) -> u32 {
        self.intern_entry(TypeEntry { tag: TY_TYPE_PARAM, flags: 0, aux: 0, a: idx, b: constraint, c: 0, d: 0 })
    }

    pub fn mk_generic_ref(&mut self, def_id: u32, args: &[u32]) -> u32 {
        let start = self.members.len() as u32;
        self.members.extend_from_slice(args);
        let entry = TypeEntry { tag: TY_GENERIC_REF, flags: 0, aux: 0, a: def_id, b: start, c: args.len() as u32, d: 0 };
        let id = self.intern_entry(entry);
        if self.types[id as usize].b != start {
            self.members.truncate(start as usize);
        }
        id
    }

    pub fn mk_recursive(&mut self, rec_id: u32, body: u32) -> u32 {
        self.intern_entry(TypeEntry { tag: TY_RECURSIVE, flags: 0, aux: 0, a: rec_id, b: body, c: 0, d: 0 })
    }

    pub fn mk_conditional(&mut self, check: u32, ext: u32, t_ty: u32, f_ty: u32) -> u32 {
        self.intern_entry(TypeEntry { tag: TY_CONDITIONAL, flags: 0, aux: 0, a: check, b: ext, c: t_ty, d: f_ty })
    }
}

pub struct LocalChecker {
    pub base_types: u32,
    pub base_props: u32,
    pub base_params: u32,
    pub base_members: u32,
    pub types: Vec<TypeEntry>,
    pub props: Vec<PropEntry>,
    pub params: Vec<ParamEntry>,
    pub members: Vec<u32>,
    pub rel_cache: RelCache,
    pub active: Vec<u64>,
    pub instantiations: u64,
    pub steps: u64,
}

impl LocalChecker {
    pub fn new(g: &SharedTypeGraph) -> Self {
        Self {
            base_types: g.types.len() as u32,
            base_props: g.props.len() as u32,
            base_params: g.params.len() as u32,
            base_members: g.members.len() as u32,
            types: Vec::with_capacity(2048),
            props: Vec::with_capacity(4096),
            params: Vec::with_capacity(1024),
            members: Vec::with_capacity(4096),
            rel_cache: RelCache::with_capacity(16384),
            active: Vec::with_capacity(64),
            instantiations: 0,
            steps: 0,
        }
    }

    #[inline]
    fn get_type(&self, g: &SharedTypeGraph, id: u32) -> TypeEntry {
        if id < self.base_types {
            g.types[id as usize]
        } else {
            self.types[(id - self.base_types) as usize]
        }
    }

    #[inline]
    fn get_prop(&self, g: &SharedTypeGraph, idx: u32) -> PropEntry {
        if idx < self.base_props {
            g.props[idx as usize]
        } else {
            self.props[(idx - self.base_props) as usize]
        }
    }

    #[inline]
    fn get_param(&self, g: &SharedTypeGraph, idx: u32) -> ParamEntry {
        if idx < self.base_params {
            g.params[idx as usize]
        } else {
            self.params[(idx - self.base_params) as usize]
        }
    }

    #[inline]
    fn get_member(&self, g: &SharedTypeGraph, idx: u32) -> u32 {
        if idx < self.base_members {
            g.members[idx as usize]
        } else {
            self.members[(idx - self.base_members) as usize]
        }
    }

    #[inline]
    fn alloc_local_type(&mut self, e: TypeEntry) -> u32 {
        let id = self.base_types + self.types.len() as u32;
        self.types.push(e);
        id
    }

    fn substitute_type(
        &mut self,
        g: &SharedTypeGraph,
        ty: u32,
        args_start: u32,
        args_len: u32,
        depth: u32,
    ) -> u32 {
        if depth > 16 {
            return ty;
        }
        let e = self.get_type(g, ty);
        match e.tag {
            TY_TYPE_PARAM => {
                if e.a < args_len {
                    self.get_member(g, args_start + e.a)
                } else {
                    ty
                }
            }
            TY_ARRAY => {
                let inner = self.substitute_type(g, e.a, args_start, args_len, depth + 1);
                if inner == e.a {
                    return ty;
                }
                self.alloc_local_type(TypeEntry {
                    tag: TY_ARRAY,
                    flags: e.flags,
                    aux: 0,
                    a: inner,
                    b: 0,
                    c: 0,
                    d: 0,
                })
            }
            TY_OBJECT => {
                let n = e.b as usize;
                let mut tmp = Vec::with_capacity(n);
                let mut changed = false;
                for i in 0..n {
                    let p = self.get_prop(g, e.a + i as u32);
                    let nt = self.substitute_type(g, p.ty, args_start, args_len, depth + 1);
                    if nt != p.ty {
                        changed = true;
                    }
                    tmp.push(PropEntry { name_id: p.name_id, ty: nt, flags: p.flags });
                }
                let nidx = if e.c != NONE_ID {
                    let nt = self.substitute_type(g, e.c, args_start, args_len, depth + 1);
                    if nt != e.c {
                        changed = true;
                    }
                    nt
                } else {
                    NONE_ID
                };
                if !changed {
                    return ty;
                }
                let start = self.base_props + self.props.len() as u32;
                self.props.extend_from_slice(&tmp);
                self.alloc_local_type(TypeEntry {
                    tag: TY_OBJECT,
                    flags: 0,
                    aux: 0,
                    a: start,
                    b: e.b,
                    c: nidx,
                    d: 0,
                })
            }
            TY_FUNCTION => {
                let n = e.b as usize;
                let mut tmp = Vec::with_capacity(n);
                let mut changed = false;
                for i in 0..n {
                    let p = self.get_param(g, e.a + i as u32);
                    let nt = self.substitute_type(g, p.ty, args_start, args_len, depth + 1);
                    if nt != p.ty {
                        changed = true;
                    }
                    tmp.push(ParamEntry { ty: nt, flags: p.flags });
                }
                let nret = self.substitute_type(g, e.c, args_start, args_len, depth + 1);
                if nret != e.c {
                    changed = true;
                }
                if !changed {
                    return ty;
                }
                let start = self.base_params + self.params.len() as u32;
                self.params.extend_from_slice(&tmp);
                self.alloc_local_type(TypeEntry {
                    tag: TY_FUNCTION,
                    flags: 0,
                    aux: 0,
                    a: start,
                    b: e.b,
                    c: nret,
                    d: 0,
                })
            }
            TY_TUPLE | TY_UNION | TY_INTERSECTION => {
                let n = e.b as usize;
                let mut tmp = Vec::with_capacity(n);
                let mut changed = false;
                for i in 0..n {
                    let m = self.get_member(g, e.a + i as u32);
                    let nm = self.substitute_type(g, m, args_start, args_len, depth + 1);
                    if nm != m {
                        changed = true;
                    }
                    tmp.push(nm);
                }
                if !changed {
                    return ty;
                }
                let start = self.base_members + self.members.len() as u32;
                self.members.extend_from_slice(&tmp);
                self.alloc_local_type(TypeEntry {
                    tag: e.tag,
                    flags: 0,
                    aux: 0,
                    a: start,
                    b: e.b,
                    c: 0,
                    d: 0,
                })
            }
            TY_CONDITIONAL => {
                let nc = self.substitute_type(g, e.a, args_start, args_len, depth + 1);
                let ne = self.substitute_type(g, e.b, args_start, args_len, depth + 1);
                let nt = self.substitute_type(g, e.c, args_start, args_len, depth + 1);
                let nf = self.substitute_type(g, e.d, args_start, args_len, depth + 1);
                if nc == e.a && ne == e.b && nt == e.c && nf == e.d {
                    return ty;
                }
                self.alloc_local_type(TypeEntry {
                    tag: TY_CONDITIONAL,
                    flags: 0,
                    aux: 0,
                    a: nc,
                    b: ne,
                    c: nt,
                    d: nf,
                })
            }
            _ => ty,
        }
    }

    fn expand_generic_ref(&mut self, g: &SharedTypeGraph, ref_id: u32) -> u32 {
        let e = self.get_type(g, ref_id);
        if (e.a as usize) >= g.defs.len() {
            return ID_UNKNOWN;
        }
        let def = g.defs[e.a as usize];
        self.instantiations += 1;
        self.substitute_type(g, def.body, e.b, e.c, 0)
    }

    pub fn is_subtype(&mut self, g: &SharedTypeGraph, s: u32, t: u32, depth: u32) -> bool {
        self.steps += 1;
        if s == t {
            return true;
        }
        if t == ID_ANY || t == ID_UNKNOWN || s == ID_ANY || s == ID_NEVER {
            return true;
        }
        if t == ID_NEVER || s == ID_UNKNOWN {
            return false;
        }
        if depth >= MAX_DEPTH {
            return false;
        }

        let cached = self.rel_cache.get(s, t);
        if cached != REL_UNKNOWN {
            return cached == REL_TRUE;
        }

        let pair_key = pack_pair(s, t);
        if self.active.contains(&pair_key) {
            return true;
        }

        let se = self.get_type(g, s);
        let te = self.get_type(g, t);

        if se.tag == TY_NUM_LIT && te.tag == TY_NUMBER {
            return true;
        }
        if se.tag == TY_STR_LIT && te.tag == TY_STRING {
            return true;
        }
        if se.tag == TY_BOOL_LIT && te.tag == TY_BOOL {
            return true;
        }
        if se.tag == TY_UNDEFINED && te.tag == TY_VOID {
            return true;
        }

        if se.tag == TY_RECURSIVE {
            self.active.push(pair_key);
            let ok = self.is_subtype(g, se.b, t, depth + 1);
            self.active.pop();
            self.rel_cache.set(s, t, if ok { REL_TRUE } else { REL_FALSE });
            return ok;
        }
        if te.tag == TY_RECURSIVE {
            self.active.push(pair_key);
            let ok = self.is_subtype(g, s, te.b, depth + 1);
            self.active.pop();
            self.rel_cache.set(s, t, if ok { REL_TRUE } else { REL_FALSE });
            return ok;
        }
        if se.tag == TY_GENERIC_REF {
            self.active.push(pair_key);
            let exp = self.expand_generic_ref(g, s);
            let ok = self.is_subtype(g, exp, t, depth + 1);
            self.active.pop();
            self.rel_cache.set(s, t, if ok { REL_TRUE } else { REL_FALSE });
            return ok;
        }
        if te.tag == TY_GENERIC_REF {
            self.active.push(pair_key);
            let exp = self.expand_generic_ref(g, t);
            let ok = self.is_subtype(g, s, exp, depth + 1);
            self.active.pop();
            self.rel_cache.set(s, t, if ok { REL_TRUE } else { REL_FALSE });
            return ok;
        }
        if se.tag == TY_CONDITIONAL {
            self.active.push(pair_key);
            let branch = if self.is_subtype(g, se.a, se.b, depth + 1) { se.c } else { se.d };
            let ok = self.is_subtype(g, branch, t, depth + 1);
            self.active.pop();
            self.rel_cache.set(s, t, if ok { REL_TRUE } else { REL_FALSE });
            return ok;
        }
        if te.tag == TY_CONDITIONAL {
            self.active.push(pair_key);
            let branch = if self.is_subtype(g, te.a, te.b, depth + 1) { te.c } else { te.d };
            let ok = self.is_subtype(g, s, branch, depth + 1);
            self.active.pop();
            self.rel_cache.set(s, t, if ok { REL_TRUE } else { REL_FALSE });
            return ok;
        }
        if se.tag == TY_TYPE_PARAM && se.b != NONE_ID {
            let ok = self.is_subtype(g, se.b, t, depth + 1);
            self.rel_cache.set(s, t, if ok { REL_TRUE } else { REL_FALSE });
            return ok;
        }

        self.active.push(pair_key);
        let result = self.check_structural(g, se, te, s, t, depth);
        self.active.pop();
        self.rel_cache.set(s, t, if result { REL_TRUE } else { REL_FALSE });
        result
    }

    fn check_structural(
        &mut self,
        g: &SharedTypeGraph,
        se: TypeEntry,
        te: TypeEntry,
        s: u32,
        t: u32,
        depth: u32,
    ) -> bool {
        if se.tag == TY_UNION {
            for i in 0..se.b {
                let m = self.get_member(g, se.a + i);
                if !self.is_subtype(g, m, t, depth + 1) {
                    return false;
                }
            }
            return true;
        }
        if te.tag == TY_INTERSECTION {
            for i in 0..te.b {
                let m = self.get_member(g, te.a + i);
                if !self.is_subtype(g, s, m, depth + 1) {
                    return false;
                }
            }
            return true;
        }
        if te.tag == TY_UNION {
            for i in 0..te.b {
                let m = self.get_member(g, te.a + i);
                if self.is_subtype(g, s, m, depth + 1) {
                    return true;
                }
            }
            return false;
        }
        if se.tag == TY_INTERSECTION {
            for i in 0..se.b {
                let m = self.get_member(g, se.a + i);
                if self.is_subtype(g, m, t, depth + 1) {
                    return true;
                }
            }
            return false;
        }
        if se.tag == TY_OBJECT && te.tag == TY_OBJECT {
            let mut si = 0u32;
            let mut ti = 0u32;
            let sn = se.b;
            let tn = te.b;
            while ti < tn {
                let tp = self.get_prop(g, te.a + ti);
                while si < sn && self.get_prop(g, se.a + si).name_id < tp.name_id {
                    si += 1;
                }
                if si < sn {
                    let sp = self.get_prop(g, se.a + si);
                    if sp.name_id == tp.name_id {
                        if (sp.flags & PROP_OPTIONAL) != 0 && (tp.flags & PROP_OPTIONAL) == 0 {
                            return false;
                        }
                        if !self.is_subtype(g, sp.ty, tp.ty, depth + 1) {
                            return false;
                        }
                        si += 1;
                        ti += 1;
                        continue;
                    }
                }
                if (tp.flags & PROP_OPTIONAL) != 0 {
                    ti += 1;
                    continue;
                }
                if se.c != NONE_ID && self.is_subtype(g, se.c, tp.ty, depth + 1) {
                    ti += 1;
                    continue;
                }
                return false;
            }
            if te.c != NONE_ID {
                if se.c != NONE_ID && !self.is_subtype(g, se.c, te.c, depth + 1) {
                    return false;
                }
                for k in 0..sn {
                    let sp = self.get_prop(g, se.a + k);
                    if !self.is_subtype(g, sp.ty, te.c, depth + 1) {
                        return false;
                    }
                }
            }
            return true;
        }
        if se.tag == TY_FUNCTION && te.tag == TY_FUNCTION {
            if !self.is_subtype(g, se.c, te.c, depth + 1) {
                return false;
            }
            let sn = se.b;
            let tn = te.b;
            let common = sn.min(tn);
            for i in 0..common {
                let sp = self.get_param(g, se.a + i);
                let tp = self.get_param(g, te.a + i);
                if !self.is_subtype(g, tp.ty, sp.ty, depth + 1) {
                    return false;
                }
            }
            if sn > tn {
                for i in tn..sn {
                    let sp = self.get_param(g, se.a + i);
                    if (sp.flags & (PARAM_OPTIONAL | PARAM_REST)) == 0 {
                        return false;
                    }
                }
            }
            return true;
        }
        if se.tag == TY_ARRAY && te.tag == TY_ARRAY {
            if se.flags != 0 && te.flags == 0 {
                return false;
            }
            return self.is_subtype(g, se.a, te.a, depth + 1);
        }
        if se.tag == TY_TUPLE && te.tag == TY_ARRAY {
            for i in 0..se.b {
                let elem = self.get_member(g, se.a + i);
                if !self.is_subtype(g, elem, te.a, depth + 1) {
                    return false;
                }
            }
            return true;
        }
        if se.tag == TY_TUPLE && te.tag == TY_TUPLE {
            if se.b != te.b {
                return false;
            }
            for i in 0..se.b {
                let sm = self.get_member(g, se.a + i);
                let tm = self.get_member(g, te.a + i);
                if !self.is_subtype(g, sm, tm, depth + 1) {
                    return false;
                }
            }
            return true;
        }
        false
    }
}

#[inline]
fn xorshift64(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

pub fn build_workload(num_files: u32, queries_per_file: u32) -> SharedTypeGraph {
    let mut g = SharedTypeGraph::new();
    let mut rng = 0x5453_424c_4f4f_4401u64;

    let mut lits = Vec::with_capacity(64);
    for i in 0..32u32 {
        lits.push(g.mk_num_lit(i));
    }
    for i in 0..32u32 {
        lits.push(g.mk_str_lit(i));
    }

    let leaves = [
        ID_NUMBER, ID_STRING, ID_BOOL, ID_VOID, ID_UNDEFINED, ID_NULL, ID_SYMBOL, ID_BIGINT,
        lits[0], lits[1], lits[32], lits[33],
    ];

    let tp0 = g.mk_type_param(0, NONE_ID);
    let tp1 = g.mk_type_param(1, NONE_ID);
    let box_body = g.mk_object(
        &[
            PropEntry { name_id: 1, ty: tp0, flags: 0 },
            PropEntry { name_id: 2, ty: ID_STRING, flags: 0 },
            PropEntry { name_id: 3, ty: ID_NUMBER, flags: PROP_READONLY },
        ],
        NONE_ID,
    );
    g.defs.push(GenericDef { id: 0, param_count: 1, body: box_body });

    let ok_obj = g.mk_object(
        &[
            PropEntry { name_id: 10, ty: lits[0], flags: 0 },
            PropEntry { name_id: 11, ty: tp0, flags: 0 },
        ],
        NONE_ID,
    );
    let err_obj = g.mk_object(
        &[
            PropEntry { name_id: 10, ty: lits[1], flags: 0 },
            PropEntry { name_id: 12, ty: tp1, flags: 0 },
        ],
        NONE_ID,
    );
    let res_body = g.mk_union(&[ok_obj, err_obj]);
    g.defs.push(GenericDef { id: 1, param_count: 2, body: res_body });

    let fn_t_u = g.mk_function(
        &[
            ParamEntry { ty: tp0, flags: 0 },
            ParamEntry { ty: ID_NUMBER, flags: PARAM_OPTIONAL },
        ],
        tp1,
    );
    let arr_t = g.mk_array(tp0, true);
    let map_body = g.mk_object(
        &[
            PropEntry { name_id: 20, ty: fn_t_u, flags: 0 },
            PropEntry { name_id: 21, ty: arr_t, flags: 0 },
        ],
        NONE_ID,
    );
    g.defs.push(GenericDef { id: 2, param_count: 2, body: map_body });

    let nullish = g.mk_union(&[ID_NULL, ID_UNDEFINED]);
    let nonnull_body = g.mk_conditional(tp0, nullish, ID_NEVER, tp0);
    g.defs.push(GenericDef { id: 3, param_count: 1, body: nonnull_body });

    let rec_placeholder = g.types.len() as u32;
    let rec_node = g.mk_recursive(0, rec_placeholder);
    let rec_arr = g.mk_array(rec_node, false);
    let rec_body = g.mk_object(
        &[
            PropEntry { name_id: 100, ty: ID_NUMBER, flags: 0 },
            PropEntry { name_id: 101, ty: rec_node, flags: PROP_OPTIONAL },
            PropEntry { name_id: 102, ty: rec_arr, flags: 0 },
        ],
        NONE_ID,
    );
    g.types[rec_node as usize] = TypeEntry { tag: TY_RECURSIVE, flags: 0, aux: 0, a: 0, b: rec_body, c: 0, d: 0 };

    let rec_node2_ph = g.types.len() as u32;
    let rec_node2 = g.mk_recursive(1, rec_node2_ph);
    let rec_arr2 = g.mk_array(rec_node2, false);
    let rec_body2 = g.mk_object(
        &[
            PropEntry { name_id: 100, ty: lits[0], flags: 0 },
            PropEntry { name_id: 101, ty: rec_node2, flags: PROP_OPTIONAL },
            PropEntry { name_id: 102, ty: rec_arr2, flags: 0 },
            PropEntry { name_id: 103, ty: ID_STRING, flags: 0 },
        ],
        NONE_ID,
    );
    g.types[rec_node2 as usize] = TypeEntry { tag: TY_RECURSIVE, flags: 0, aux: 0, a: 1, b: rec_body2, c: 0, d: 0 };

    let mut pool = Vec::with_capacity(4096);
    pool.push(rec_node);
    pool.push(rec_node2);

    for _oi in 0..600usize {
        let pcount = (4 + (xorshift64(&mut rng) % 10)) as usize;
        let mut plist = Vec::with_capacity(pcount);
        let base_field = (xorshift64(&mut rng) % 6) as u32;
        for pi in 0..pcount {
            let name_id = base_field + (pi as u32 * 2) + (xorshift64(&mut rng) % 2) as u32;
            let r = xorshift64(&mut rng);
            let pty = if pool.len() > 8 && (r % 5) == 0 {
                pool[(r % pool.len() as u64) as usize]
            } else {
                leaves[(r % leaves.len() as u64) as usize]
            };
            let pflags = if (r & 7) == 0 {
                PROP_OPTIONAL
            } else if (r & 7) == 1 {
                PROP_READONLY
            } else {
                0
            };
            plist.push(PropEntry { name_id, ty: pty, flags: pflags });
        }
        let mut dedup: Vec<PropEntry> = Vec::with_capacity(plist.len());
        for p in plist {
            if !dedup.iter().any(|d| d.name_id == p.name_id) {
                dedup.push(p);
            }
        }
        let oid = g.mk_object(&dedup, NONE_ID);
        pool.push(oid);
    }

    for _ui in 0..400usize {
        let k = (2 + (xorshift64(&mut rng) % 6)) as usize;
        let mut ms = Vec::with_capacity(k);
        for _ in 0..k {
            ms.push(pool[(xorshift64(&mut rng) % pool.len() as u64) as usize]);
        }
        let uid = g.mk_union(&ms);
        pool.push(uid);
    }
    for _ii in 0..250usize {
        let a = pool[(xorshift64(&mut rng) % pool.len() as u64) as usize];
        let b = pool[(xorshift64(&mut rng) % pool.len() as u64) as usize];
        let iid = g.mk_intersection(&[a, b]);
        pool.push(iid);
    }
    for _fi in 0..300usize {
        let pc = (1 + (xorshift64(&mut rng) % 4)) as usize;
        let mut ps = Vec::with_capacity(pc);
        for j in 0..pc {
            let pty = pool[(xorshift64(&mut rng) % pool.len() as u64) as usize];
            let pf = if j + 1 == pc && (xorshift64(&mut rng) & 3) == 0 { PARAM_OPTIONAL } else { 0 };
            ps.push(ParamEntry { ty: pty, flags: pf });
        }
        let ret = pool[(xorshift64(&mut rng) % pool.len() as u64) as usize];
        let fid = g.mk_function(&ps, ret);
        pool.push(fid);
    }
    for gi in 0..400u64 {
        let kind = gi % 4;
        if kind == 0 {
            let a0 = pool[(xorshift64(&mut rng) % pool.len() as u64) as usize];
            let id = g.mk_generic_ref(0, &[a0]);
            pool.push(id);
        } else if kind == 1 {
            let a0 = pool[(xorshift64(&mut rng) % pool.len() as u64) as usize];
            let a1 = pool[(xorshift64(&mut rng) % pool.len() as u64) as usize];
            let id = g.mk_generic_ref(1, &[a0, a1]);
            pool.push(id);
        } else if kind == 2 {
            let a0 = pool[(xorshift64(&mut rng) % pool.len() as u64) as usize];
            let a1 = pool[(xorshift64(&mut rng) % pool.len() as u64) as usize];
            let id = g.mk_generic_ref(2, &[a0, a1]);
            pool.push(id);
        } else {
            let a0 = pool[(xorshift64(&mut rng) % pool.len() as u64) as usize];
            let nullable = g.mk_union(&[a0, ID_NULL]);
            let id = g.mk_generic_ref(3, &[nullable]);
            pool.push(id);
        }
    }
    for ti in 0..150u64 {
        let a = pool[(xorshift64(&mut rng) % pool.len() as u64) as usize];
        let b = pool[(xorshift64(&mut rng) % pool.len() as u64) as usize];
        let tid = g.mk_tuple(&[a, b]);
        pool.push(tid);
        let aid = g.mk_array(a, (ti & 1) == 1);
        pool.push(aid);
    }

    let plen = pool.len() as u64;
    for f in 0..num_files as u64 {
        let qstart = g.queries.len() as u32;
        let fbase = (f * 37) % plen;
        let fwin = 128u64;
        for q in 0..queries_per_file as u64 {
            let r1 = xorshift64(&mut rng);
            let r2 = xorshift64(&mut rng);
            let s = if (q & 3) == 0 {
                pool[(r1 % plen) as usize]
            } else {
                pool[((fbase + (r1 % fwin)) % plen) as usize]
            };
            let t = if (q & 3) == 0 {
                pool[(r2 % plen) as usize]
            } else {
                pool[((fbase + (r2 % fwin)) % plen) as usize]
            };
            g.queries.push(SubtypeQuery { source: s, target: t, file_idx: f as u32 });
        }
        g.files.push(FileSlice { start: qstart, len: queries_per_file });
    }
    g
}

#[derive(Clone, Copy, Debug)]
pub struct CheckStats {
    pub total: u64,
    pub passed: u64,
    pub failed: u64,
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub instantiations: u64,
    pub steps: u64,
    pub checksum: u64,
}

pub fn check_file_range(g: &SharedTypeGraph, file_lo: usize, file_hi: usize) -> CheckStats {
    let mut loc = LocalChecker::new(g);
    let mut passed = 0u64;
    let mut failed = 0u64;
    let mut h = 0xcbf29ce484222325u64;
    for fi in file_lo..file_hi {
        let fs = g.files[fi];
        let q0 = fs.start as usize;
        let q1 = q0 + fs.len as usize;
        for qi in q0..q1 {
            let q = g.queries[qi];
            let ok = loc.is_subtype(g, q.source, q.target, 0);
            if ok {
                passed += 1;
            } else {
                failed += 1;
            }
            let bit = if ok { 1u64 } else { 0u64 };
            h = fnv_mix(h, (((q.source as u64) << 32) | (q.target as u64)) ^ (bit << 63));
        }
    }
    CheckStats {
        total: passed + failed,
        passed,
        failed,
        cache_hits: loc.rel_cache.hits,
        cache_misses: loc.rel_cache.misses,
        instantiations: loc.instantiations,
        steps: loc.steps,
        checksum: h,
    }
}

pub fn run_parallel(g: &SharedTypeGraph, workers: usize) -> CheckStats {
    let n_files = g.files.len();
    let w = workers.max(1).min(n_files);
    if w <= 1 {
        return check_file_range(g, 0, n_files);
    }
    let parts: Vec<CheckStats> = (0..w)
        .into_par_iter()
        .map(|wid| {
            let lo = (wid * n_files) / w;
            let hi = ((wid + 1) * n_files) / w;
            check_file_range(g, lo, hi)
        })
        .collect();
    merge_stats(&parts)
}

pub fn run_parallel_shared_mutex(g: &SharedTypeGraph, workers: usize) -> CheckStats {
    let n_files = g.files.len();
    let w = workers.max(1).min(n_files);
    let shared_cache = Mutex::new(RelCache::with_capacity(65536));
    let parts: Vec<CheckStats> = (0..w)
        .into_par_iter()
        .map(|wid| {
            let lo = (wid * n_files) / w;
            let hi = ((wid + 1) * n_files) / w;
            let mut loc = LocalChecker::new(g);
            let mut passed = 0u64;
            let mut failed = 0u64;
            let mut h = 0xcbf29ce484222325u64;
            for fi in lo..hi {
                let fs = g.files[fi];
                let q0 = fs.start as usize;
                let q1 = q0 + fs.len as usize;
                for qi in q0..q1 {
                    let q = g.queries[qi];
                    let cached = shared_cache.lock().unwrap().get(q.source, q.target);
                    let ok = if cached != REL_UNKNOWN {
                        cached == REL_TRUE
                    } else {
                        let r = loc.is_subtype(g, q.source, q.target, 0);
                        shared_cache
                            .lock()
                            .unwrap()
                            .set(q.source, q.target, if r { REL_TRUE } else { REL_FALSE });
                        r
                    };
                    if ok {
                        passed += 1;
                    } else {
                        failed += 1;
                    }
                    let bit = if ok { 1u64 } else { 0u64 };
                    h = fnv_mix(h, (((q.source as u64) << 32) | (q.target as u64)) ^ (bit << 63));
                }
            }
            CheckStats {
                total: passed + failed,
                passed,
                failed,
                cache_hits: loc.rel_cache.hits,
                cache_misses: loc.rel_cache.misses,
                instantiations: loc.instantiations,
                steps: loc.steps,
                checksum: h,
            }
        })
        .collect();
    merge_stats(&parts)
}

fn merge_stats(parts: &[CheckStats]) -> CheckStats {
    let mut acc = CheckStats {
        total: 0,
        passed: 0,
        failed: 0,
        cache_hits: 0,
        cache_misses: 0,
        instantiations: 0,
        steps: 0,
        checksum: 0xcbf29ce484222325u64,
    };
    for &p in parts {
        acc.total += p.total;
        acc.passed += p.passed;
        acc.failed += p.failed;
        acc.cache_hits += p.cache_hits;
        acc.cache_misses += p.cache_misses;
        acc.instantiations += p.instantiations;
        acc.steps += p.steps;
        acc.checksum = fnv_mix(acc.checksum, p.checksum);
    }
    acc
}
