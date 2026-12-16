//! Full spec validation (ctrl stack + unreachable polymorphism) — the JIT safety
//! net. Accepts floats (FP supported from day one).

use alloc::collections::BTreeSet;
use alloc::vec::Vec;

use crate::binary::*;
use crate::Error;

// Spec limits (interp::MAX_PAGES/MAX_TABLE_ENTRIES are the runtime resource
// caps, which are the smaller numbers in a kernel build).
const SPEC_MAX_MEM_PAGES: u64 = 65536;
const SPEC_MAX_TABLE_ENTRIES: u64 = 1 << 32;
const MAX_LOCALS: usize = 1_000_000;

/// Validate a decoded module.
pub fn validate(m: &Module) -> Result<(), Error> {
    let (n_if, n_it, n_im, n_ig) = m.import_counts();
    let nfuncs = n_if as usize + m.funcs.len();
    let ntables = n_it as usize + m.tables.len();
    let nmems = n_im as usize + m.mems.len();
    let nglobals = n_ig as usize + m.globals.len();

    let verr = |msg: &str| Error::Validate(msg.into());

    for imp in &m.imports {
        if let ImportDesc::Func(t) = imp.desc {
            if t as usize >= m.types.len() {
                return Err(verr("import func type index out of range"));
            }
        }
    }
    for &t in &m.funcs {
        if t as usize >= m.types.len() {
            return Err(verr("func type index out of range"));
        }
    }

    let mut table_types: Vec<RefType> = Vec::new();
    for imp in &m.imports {
        match &imp.desc {
            ImportDesc::Table(t) => {
                check_limits(&t.limits, SPEC_MAX_TABLE_ENTRIES)?;
                table_types.push(t.elem);
            }
            ImportDesc::Mem(mm) => check_limits(&mm.limits, SPEC_MAX_MEM_PAGES)?,
            ImportDesc::Global(_) => {}
            ImportDesc::Func(_) => {}
        }
    }
    for t in &m.tables {
        check_limits(&t.limits, SPEC_MAX_TABLE_ENTRIES)?;
        table_types.push(t.elem);
    }
    for mm in &m.mems {
        check_limits(&mm.limits, SPEC_MAX_MEM_PAGES)?;
    }

    // ref.func declared set (elem entries, func exports, global init exprs)
    let declared = declared_refs(m);

    // globals: init expr type must match, declared-before-use for
    // global.get of module-defined globals
    for (i, g) in m.globals.iter().enumerate() {
        let mut ev = ConstEval::new(m, n_ig, i, &declared);
        let v = ev.eval(&g.init)?;
        if v != g.ty.val {
            return Err(verr("global init type mismatch"));
        }
    }

    // table inline-init exprs: the table section precedes the global section
    // in the binary format, so only imported globals are visible there
    for t in &m.tables {
        if let Some(init) = &t.init {
            let mut ev = ConstEval::new(m, n_ig, 0, &declared);
            if ev.eval(init)? != t.elem.valtype() {
                return Err(verr("table init type mismatch"));
            }
        }
    }

    // elems: offset i32, entries match the segment type
    for seg in &m.elems {
        if let Some(off) = &seg.offset {
            let mut ev = ConstEval::new(m, n_ig, nglobals, &declared);
            if ev.eval(off)? != ValType::I32 {
                return Err(verr("elem offset must be i32"));
            }
        }
        // active segments (with an offset) need the table to exist and
        // the segment type must match the table's element type
        if seg.offset.is_some() {
            if seg.tableidx as usize >= ntables {
                return Err(verr("unknown table"));
            }
            let seg_ty = seg.kind.map(|r| r.valtype());
            let tab_ty = table_types[seg.tableidx as usize].valtype();
            if let Some(st) = seg_ty {
                if st != tab_ty {
                    return Err(verr("elem segment type does not match table type"));
                }
            }
        }
        let seg_ty = seg.kind.map(|r| r.valtype());
        for item in &seg.init {
            match item {
                ElemInit::Func(f) => {
                    if *f as usize >= nfuncs {
                        return Err(verr("elem func index out of range"));
                    }
                }
                ElemInit::Expr(ce) => {
                    let mut ev = ConstEval::new(m, n_ig, nglobals, &declared);
                    let v = ev.eval(ce)?;
                    // for active segments the required type is the table's
                    let want = if seg.offset.is_some() {
                        Some(table_types[seg.tableidx as usize].valtype())
                    } else {
                        seg_ty
                    };
                    if let Some(want) = want {
                        if want != v {
                            return Err(verr("elem entry type mismatch"));
                        }
                    } else if !is_ref(&v) {
                        return Err(verr("elem entry must be a reference"));
                    }
                }
            }
        }
    }

    // data count consistency
    if let Some(dc) = m.data_count {
        if dc as usize != m.datas.len() {
            return Err(verr("data count does not match data section length"));
        }
    }
    for d in &m.datas {
        if let Some(off) = &d.offset {
            let mut ev = ConstEval::new(m, n_ig, nglobals, &declared);
            if ev.eval(off)? != ValType::I32 {
                return Err(verr("data offset must be i32"));
            }
            if d.memidx as usize >= nmems {
                return Err(verr("unknown memory"));
            }
        }
    }

    // exports: unique names, index bounds
    let mut names: BTreeSet<alloc::rc::Rc<str>> = BTreeSet::new();
    for e in &m.exports {
        if !names.insert(e.name.clone()) {
            return Err(verr("duplicate export name"));
        }
        let ok = match e.kind {
            ExportKind::Func => (e.idx as usize) < nfuncs,
            ExportKind::Table => (e.idx as usize) < ntables,
            ExportKind::Mem => (e.idx as usize) < nmems,
            ExportKind::Global => (e.idx as usize) < nglobals,
        };
        if !ok {
            return Err(verr("export index out of range"));
        }
    }

    // start: any func (imported or defined) with type [] -> []
    if let Some(s) = m.start {
        if (s as usize) >= nfuncs {
            return Err(verr("start func index out of range"));
        }
        let tidx = if (s as usize) < n_if as usize {
            let mut k = 0;
            let mut found = None;
            for imp in &m.imports {
                if let ImportDesc::Func(t) = imp.desc {
                    if k == s as usize {
                        found = Some(t);
                        break;
                    }
                    k += 1;
                }
            }
            found.ok_or_else(|| verr("start func index out of range"))? as usize
        } else {
            m.funcs[(s - n_if) as usize] as usize
        };
        let t = &m.types[tidx];
        if !t.params.is_empty() || !t.results.is_empty() {
            return Err(verr("start func must have type [] -> []"));
        }
    }

    // function bodies
    for (i, code) in m.codes.iter().enumerate() {
        let ftype = &m.types[m.funcs[i] as usize];
        let ctx = FuncCtx {
            nfuncs,
            ntables,
            nmems,
            table_types: &table_types,
            has_data_count: m.data_count.is_some(),
        };
        validate_func(m, code, ftype, &ctx)
            .map_err(|e| Error::Validate(alloc::format!("func {}: {}", i, e)))?;
    }

    Ok(())
}

fn check_limits(l: &Limits, max_entries: u64) -> Result<(), Error> {
    if let Some(max) = l.max {
        if max < l.min {
            return Err(Error::Validate("limits max < min".into()));
        }
        if max > max_entries {
            return Err(Error::Validate("limits max too large".into()));
        }
    }
    if l.min > max_entries {
        return Err(Error::Validate("limits min too large".into()));
    }
    Ok(())
}

fn is_ref(t: &ValType) -> bool {
    matches!(t, ValType::FuncRef | ValType::ExternRef)
}

fn collect_declared_refs(ce: &ConstExpr, set: &mut BTreeSet<u32>) {
    for op in &ce.0 {
        if let ConstOp::RefFunc(f) = op {
            set.insert(*f);
        }
    }
}

/// The ref.func declared set: func exports, elem entries, and ref.func in
/// global init const exprs (the start function does NOT declare).
fn declared_refs(m: &Module) -> BTreeSet<u32> {
    let mut declared = BTreeSet::new();
    for e in &m.exports {
        if e.kind == ExportKind::Func {
            declared.insert(e.idx);
        }
    }
    for seg in &m.elems {
        for item in &seg.init {
            match item {
                ElemInit::Func(f) => {
                    declared.insert(*f);
                }
                ElemInit::Expr(ce) => collect_declared_refs(ce, &mut declared),
            }
        }
    }
    for g in &m.globals {
        collect_declared_refs(&g.init, &mut declared);
    }
    declared
}

struct ConstEval<'a> {
    m: &'a Module,
    n_imported_globals: u32,
    cur_global: usize, // globals.len() when not inside a global init
    declared: &'a BTreeSet<u32>,
}

impl<'a> ConstEval<'a> {
    fn new(m: &'a Module, n_ig: u32, cur_global: usize, declared: &'a BTreeSet<u32>) -> Self {
        ConstEval {
            m,
            n_imported_globals: n_ig,
            cur_global,
            declared,
        }
    }

    fn eval(&mut self, ce: &ConstExpr) -> Result<ValType, Error> {
        let mut stack: Vec<ValType> = Vec::new();
        for op in &ce.0 {
            match op {
                ConstOp::I32Const(_) => stack.push(ValType::I32),
                ConstOp::I64Const(_) => stack.push(ValType::I64),
                ConstOp::F32Const(_) => stack.push(ValType::F32),
                ConstOp::F64Const(_) => stack.push(ValType::F64),
                ConstOp::GlobalGet(idx) => {
                    let g = self.global(*idx)?;
                    if g.mutable {
                        return Err(Error::Validate(
                            "global.get of mutable global in const expr".into(),
                        ));
                    }
                    if (*idx as usize) >= self.n_imported_globals as usize {
                        let local = *idx as usize - self.n_imported_globals as usize;
                        if local >= self.cur_global {
                            return Err(Error::Validate(
                                "global.get of not-yet-declared global in const expr".into(),
                            ));
                        }
                    }
                    stack.push(g.val);
                }
                ConstOp::RefNull(rt) => stack.push(rt.valtype()),
                ConstOp::RefFunc(f) => {
                    if *f as usize >= self.m.funcs.len() + self.m.import_counts().0 as usize
                        || !self.declared.contains(f)
                    {
                        return Err(Error::Validate("unknown function".into()));
                    }
                    stack.push(ValType::FuncRef);
                }
                ConstOp::I32Add | ConstOp::I32Sub | ConstOp::I32Mul => {
                    bin(&mut stack, ValType::I32)?;
                }
                ConstOp::I64Add | ConstOp::I64Sub | ConstOp::I64Mul => {
                    bin(&mut stack, ValType::I64)?;
                }
            }
        }
        if stack.len() != 1 {
            return Err(Error::Validate(
                "const expr must produce exactly one value".into(),
            ));
        }
        Ok(stack[0])
    }

    fn global(&self, idx: u32) -> Result<GlobalType, Error> {
        let n_ig = self.n_imported_globals as usize;
        if (idx as usize) < n_ig {
            let mut ig = 0;
            for imp in &self.m.imports {
                if let ImportDesc::Global(g) = imp.desc {
                    if ig == idx as usize {
                        return Ok(g);
                    }
                    ig += 1;
                }
            }
            unreachable!()
        } else {
            self.m
                .globals
                .get(idx as usize - n_ig)
                .map(|g| g.ty)
                .ok_or_else(|| Error::Validate("global index out of range".into()))
        }
    }
}

fn bin(stack: &mut Vec<ValType>, t: ValType) -> Result<(), Error> {
    let b = stack.pop();
    let a = stack.pop();
    match (a, b) {
        (Some(x), Some(y)) if x == t && y == t => {
            stack.push(t);
            Ok(())
        }
        _ => Err(Error::Validate("const op type mismatch".into())),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum VType {
    Known(ValType),
    Unknown,
}

impl VType {
    fn matches(self, want: ValType) -> bool {
        match self {
            VType::Unknown => true,
            VType::Known(t) => t == want,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CtrlOp {
    Block,
    Loop,
    If,
}

struct Ctrl {
    op: CtrlOp,
    params: Vec<ValType>,
    results: Vec<ValType>,
    height: usize,
    unreachable: bool,
    else_seen: bool,
}

impl Ctrl {
    fn label_types(&self) -> &[ValType] {
        match self.op {
            CtrlOp::Loop => &self.params,
            _ => &self.results,
        }
    }
}

struct FuncValidator<'a> {
    m: &'a Module,
    stack: Vec<VType>,
    ctrl: Vec<Ctrl>,
    nfuncs: usize,
    ntables: usize,
    nmems: usize,
    n_imported_funcs: u32,
    table_types: &'a [RefType],
    has_data_count: bool,
    locals: Vec<ValType>,
    global_types: Vec<GlobalType>,
    declared: BTreeSet<u32>,
}

/// Per-module counts/slices a function body is validated against.
struct FuncCtx<'a> {
    nfuncs: usize,
    ntables: usize,
    nmems: usize,
    table_types: &'a [RefType],
    has_data_count: bool,
}

fn validate_func(m: &Module, code: &Code, ftype: &FuncType, ctx: &FuncCtx) -> Result<(), Error> {
    let mut locals: Vec<ValType> = ftype.params.clone();
    for (count, ty) in &code.locals {
        // check before expanding: a single huge count must fail validation,
        // not allocate it first
        if locals.len().saturating_add(*count as usize) > MAX_LOCALS {
            return Err(Error::Validate("too many locals".into()));
        }
        for _ in 0..*count {
            locals.push(*ty);
        }
    }

    let mut global_types: Vec<GlobalType> = Vec::new();
    for imp in &m.imports {
        if let ImportDesc::Global(g) = imp.desc {
            global_types.push(g);
        }
    }
    for g in &m.globals {
        global_types.push(g.ty);
    }

    let mut v = FuncValidator {
        m,
        stack: Vec::new(),
        ctrl: Vec::new(),
        nfuncs: ctx.nfuncs,
        ntables: ctx.ntables,
        nmems: ctx.nmems,
        n_imported_funcs: m.import_counts().0,
        table_types: ctx.table_types,
        has_data_count: ctx.has_data_count,
        locals,
        global_types,
        declared: declared_refs(m),
    };

    v.ctrl.push(Ctrl {
        op: CtrlOp::Block,
        params: ftype.params.clone(),
        results: ftype.results.clone(),
        height: 0,
        unreachable: false,
        else_seen: false,
    });

    for (n, op) in code.body.iter().enumerate() {
        v.op(op)
            .map_err(|e| Error::Validate(alloc::format!("at op {} ({:?}): {}", n, op, e)))?;
    }

    // the decoder keeps the final End as an op, so it consumed the function
    // frame; ctrl must be empty and the stack must hold exactly the results
    if !v.ctrl.is_empty() {
        return Err(Error::Validate("missing end".into()));
    }
    if v.stack.len() != ftype.results.len() {
        return Err(Error::Validate(
            "result arity mismatch at end of function".into(),
        ));
    }
    for (i, t) in ftype.results.iter().enumerate() {
        if !v.stack[i].matches(*t) {
            return Err(Error::Validate(
                "result type mismatch at end of function".into(),
            ));
        }
    }
    Ok(())
}

impl<'a> FuncValidator<'a> {
    fn err(&self, msg: &str) -> Error {
        Error::Validate(msg.into())
    }

    fn push(&mut self, t: ValType) {
        self.stack.push(VType::Known(t));
    }

    fn push_vt(&mut self, v: VType) {
        self.stack.push(v);
    }

    /// Spec `pop_val()`: at the frame height, only unreachable frames may
    /// still pop (returning Unknown/Bot); otherwise underflow is an error.
    fn pop(&mut self) -> Result<VType, Error> {
        let f = self.ctrl.last().unwrap();
        if self.stack.len() == f.height {
            if f.unreachable {
                return Ok(VType::Unknown);
            }
            return Err(self.err("stack underflow"));
        }
        Ok(self.stack.pop().unwrap_or(VType::Unknown))
    }

    fn pop_expect(&mut self, want: ValType) -> Result<VType, Error> {
        let got = self.pop()?;
        if !got.matches(want) {
            return Err(self.err("type mismatch"));
        }
        Ok(got)
    }

    fn resolve_blocktype(&self, bt: &BlockType) -> Result<(Vec<ValType>, Vec<ValType>), Error> {
        match bt {
            BlockType::Empty => Ok((Vec::new(), Vec::new())),
            BlockType::Val(t) => Ok((Vec::new(), alloc::vec![*t])),
            BlockType::TypeIdx(i) => {
                let t = self
                    .m
                    .types
                    .get(*i as usize)
                    .ok_or_else(|| self.err("block type index out of range"))?;
                Ok((t.params.clone(), t.results.clone()))
            }
        }
    }

    fn enter_block(&mut self, op: CtrlOp, bt: &BlockType) -> Result<(), Error> {
        let (params, results) = self.resolve_blocktype(bt)?;
        for t in params.iter().rev() {
            self.pop_expect(*t)?;
        }
        let height = self.stack.len();
        for t in &params {
            self.push(*t);
        }
        self.ctrl.push(Ctrl {
            op,
            params,
            results,
            height,
            unreachable: false,
            else_seen: false,
        });
        Ok(())
    }

    fn pop_ctrl(&mut self) -> Result<Ctrl, Error> {
        let last = self
            .ctrl
            .last()
            .ok_or_else(|| self.err("control stack underflow"))?;
        let results = last.results.clone();
        let height = last.height;
        // validate results against the frame still on the ctrl stack
        for t in results.iter().rev() {
            self.pop_expect(*t)?;
        }
        if self.stack.len() != height {
            return Err(self.err("stack height mismatch at end of block"));
        }
        Ok(self.ctrl.pop().unwrap())
    }

    fn set_unreachable(&mut self) {
        let f = self.ctrl.last_mut().unwrap();
        f.unreachable = true;
        self.stack.truncate(f.height);
    }

    fn func_type(&self, f: usize) -> Result<&FuncType, Error> {
        if f >= self.nfuncs {
            return Err(self.err("func index out of range"));
        }
        let tidx = if f < self.n_imported_funcs as usize {
            self.m
                .imports
                .iter()
                .filter_map(|i| match i.desc {
                    ImportDesc::Func(t) => Some(t),
                    _ => None,
                })
                .nth(f)
                .ok_or_else(|| self.err("import func index out of range"))? as usize
        } else {
            self.m.funcs[f - self.n_imported_funcs as usize] as usize
        };
        self.m
            .types
            .get(tidx)
            .ok_or_else(|| self.err("func type index out of range"))
    }

    fn op(&mut self, op: &Op) -> Result<(), Error> {
        use Op::*;
        match op {
            Unreachable => self.set_unreachable(),
            Nop => {}
            Block(bt) => self.enter_block(CtrlOp::Block, bt)?,
            Loop(bt) => self.enter_block(CtrlOp::Loop, bt)?,
            If(bt) => {
                self.pop_expect(ValType::I32)?;
                self.enter_block(CtrlOp::If, bt)?;
            }
            Else => {
                let f = self.pop_ctrl()?;
                if f.op != CtrlOp::If {
                    return Err(self.err("else without if"));
                }
                let height = self.stack.len();
                for t in &f.params {
                    self.push(*t);
                }
                self.ctrl.push(Ctrl {
                    op: CtrlOp::If,
                    params: f.params,
                    results: f.results,
                    height,
                    unreachable: false,
                    else_seen: true,
                });
            }
            End => {
                let f = self.pop_ctrl()?;
                if f.op == CtrlOp::If && !f.else_seen && f.params != f.results {
                    return Err(self.err("if without else requires params == results"));
                }
                for t in &f.results {
                    self.push(*t);
                }
            }
            Br(l) => {
                let l = *l as usize;
                if l >= self.ctrl.len() {
                    return Err(self.err("branch label out of range"));
                }
                let lt = self.ctrl[self.ctrl.len() - 1 - l].label_types().to_vec();
                for t in lt.iter().rev() {
                    self.pop_expect(*t)?;
                }
                self.set_unreachable();
            }
            BrIf(l) => {
                let l = *l as usize;
                if l >= self.ctrl.len() {
                    return Err(self.err("branch label out of range"));
                }
                self.pop_expect(ValType::I32)?;
                let lt = self.ctrl[self.ctrl.len() - 1 - l].label_types().to_vec();
                // spec: pop_vals then push_vals of the LABEL TYPES
                for t in lt.iter().rev() {
                    self.pop_expect(*t)?;
                }
                for t in &lt {
                    self.push(*t);
                }
            }
            BrTable(targets, default) => {
                self.pop_expect(ValType::I32)?;
                let dl = *default as usize;
                if dl >= self.ctrl.len() {
                    return Err(self.err("branch label out of range"));
                }
                let def_len = self.ctrl[self.ctrl.len() - 1 - dl].label_types().len();
                let mut all = targets.clone();
                all.push(*default);
                for l in &all {
                    let l = *l as usize;
                    if l >= self.ctrl.len() {
                        return Err(self.err("branch label out of range"));
                    }
                    let lt = self.ctrl[self.ctrl.len() - 1 - l].label_types().to_vec();
                    if lt.len() != def_len {
                        return Err(self.err("br_table labels must have equal arity"));
                    }
                    let mut popped: Vec<VType> = Vec::with_capacity(lt.len());
                    for t in lt.iter().rev() {
                        popped.push(self.pop_expect(*t)?);
                    }
                    for v in popped.into_iter().rev() {
                        self.push_vt(v);
                    }
                }
                self.set_unreachable();
            }
            Return => {
                let results = self.ctrl[0].results.clone();
                for t in results.iter().rev() {
                    self.pop_expect(*t)?;
                }
                self.set_unreachable();
            }
            Call(f) => {
                let t = self.func_type(*f as usize)?.clone();
                for p in t.params.iter().rev() {
                    self.pop_expect(*p)?;
                }
                for r in &t.results {
                    self.push(*r);
                }
            }
            CallIndirect { typeidx, tableidx } => {
                if *tableidx as usize >= self.ntables {
                    return Err(self.err("call_indirect table index out of range"));
                }
                if self.table_types[*tableidx as usize] != RefType::Func {
                    return Err(self.err("call_indirect on non-funcref table"));
                }
                let t = self
                    .m
                    .types
                    .get(*typeidx as usize)
                    .ok_or_else(|| self.err("call_indirect type index out of range"))?
                    .clone();
                self.pop_expect(ValType::I32)?;
                for p in t.params.iter().rev() {
                    self.pop_expect(*p)?;
                }
                for r in &t.results {
                    self.push(*r);
                }
            }
            Drop => {
                self.pop()?;
            }
            Select(tys) => {
                self.pop_expect(ValType::I32)?;
                if tys.is_empty() {
                    // untyped select: two operands must be numeric and equal
                    // (Unknown/Bot matches anything)
                    let t1 = self.pop()?;
                    let t2 = self.pop()?;
                    let num = |t: VType| match t {
                        VType::Unknown => true,
                        VType::Known(v) => {
                            matches!(v, ValType::I32 | ValType::I64 | ValType::F32 | ValType::F64)
                        }
                    };
                    if !num(t1) || !num(t2) {
                        return Err(self.err("select on non-numeric type"));
                    }
                    if t1 != t2 && t1 != VType::Unknown && t2 != VType::Unknown {
                        return Err(self.err("type mismatch"));
                    }
                    self.push_vt(if t1 == VType::Unknown { t2 } else { t1 });
                } else {
                    if tys.len() != 1 {
                        return Err(self.err("typed select must have exactly one type"));
                    }
                    // any value type is allowed (refs included)
                    let t = tys[0];
                    self.pop_expect(t)?;
                    self.pop_expect(t)?;
                    self.push(t);
                }
            }
            LocalGet(l) => {
                let t = *self
                    .locals
                    .get(*l as usize)
                    .ok_or_else(|| self.err("local index out of range"))?;
                self.push(t);
            }
            LocalSet(l) => {
                let t = *self
                    .locals
                    .get(*l as usize)
                    .ok_or_else(|| self.err("local index out of range"))?;
                self.pop_expect(t)?;
            }
            LocalTee(l) => {
                let t = *self
                    .locals
                    .get(*l as usize)
                    .ok_or_else(|| self.err("local index out of range"))?;
                self.pop_expect(t)?;
                self.push(t);
            }
            GlobalGet(g) => {
                let t = self
                    .global_types
                    .get(*g as usize)
                    .ok_or_else(|| self.err("global index out of range"))?;
                self.push(t.val);
            }
            GlobalSet(g) => {
                let t = self
                    .global_types
                    .get(*g as usize)
                    .ok_or_else(|| self.err("global index out of range"))?;
                if !t.mutable {
                    return Err(self.err("global.set on immutable global"));
                }
                self.pop_expect(t.val)?;
            }
            TableGet(t) => {
                self.table(*t)?;
                self.pop_expect(ValType::I32)?;
                self.push(self.table_types[*t as usize].valtype());
            }
            TableSet(t) => {
                self.table(*t)?;
                let rt = self.table_types[*t as usize].valtype();
                self.pop_expect(rt)?;
                self.pop_expect(ValType::I32)?;
            }
            TableGrow(t) => {
                self.table(*t)?;
                let rt = self.table_types[*t as usize].valtype();
                // [reftype, i32] -> [i32]: delta (i32) is on top
                self.pop_expect(ValType::I32)?;
                self.pop_expect(rt)?;
                self.push(ValType::I32);
            }
            TableSize(t) => {
                self.table(*t)?;
                self.push(ValType::I32);
            }
            TableFill(t) => {
                self.table(*t)?;
                let rt = self.table_types[*t as usize].valtype();
                self.pop_expect(ValType::I32)?; // size
                self.pop_expect(rt)?; // value
                self.pop_expect(ValType::I32)?; // dest
            }
            TableInit { elemidx, tableidx } => {
                if *elemidx as usize >= self.m.elems.len() {
                    return Err(self.err("elem index out of range"));
                }
                self.table(*tableidx)?;
                let seg_ty = self.m.elems[*elemidx as usize]
                    .kind
                    .map(|r| r.valtype())
                    .unwrap_or(ValType::FuncRef);
                if seg_ty != self.table_types[*tableidx as usize].valtype() {
                    return Err(self.err("table.init elem/table type mismatch"));
                }
                self.pop_expect(ValType::I32)?;
                self.pop_expect(ValType::I32)?;
                self.pop_expect(ValType::I32)?;
            }
            ElemDrop(e) => {
                if *e as usize >= self.m.elems.len() {
                    return Err(self.err("elem index out of range"));
                }
            }
            TableCopy { dst, src } => {
                self.table(*dst)?;
                self.table(*src)?;
                if self.table_types[*dst as usize] != self.table_types[*src as usize] {
                    return Err(self.err("table.copy type mismatch"));
                }
                self.pop_expect(ValType::I32)?;
                self.pop_expect(ValType::I32)?;
                self.pop_expect(ValType::I32)?;
            }
            Load {
                ty, size, memarg, ..
            } => {
                self.need_mem()?;
                let natural = match size {
                    1 => 0,
                    2 => 1,
                    4 => 2,
                    8 => 3,
                    _ => return Err(self.err("bad load size")),
                };
                if memarg.align > natural {
                    return Err(self.err("alignment must not exceed natural alignment"));
                }
                // without memory64 the offset must fit the i32 address type
                if memarg.offset > u32::MAX as u64 {
                    return Err(self.err("offset out of range"));
                }
                self.pop_expect(ValType::I32)?;
                self.push(*ty);
            }
            Store { ty, size, memarg } => {
                self.need_mem()?;
                let natural = match size {
                    1 => 0,
                    2 => 1,
                    4 => 2,
                    8 => 3,
                    _ => return Err(self.err("bad store size")),
                };
                if memarg.align > natural {
                    return Err(self.err("alignment must not exceed natural alignment"));
                }
                if memarg.offset > u32::MAX as u64 {
                    return Err(self.err("offset out of range"));
                }
                self.pop_expect(*ty)?;
                self.pop_expect(ValType::I32)?;
            }
            MemorySize => {
                self.need_mem()?;
                self.push(ValType::I32);
            }
            MemoryGrow => {
                self.need_mem()?;
                self.pop_expect(ValType::I32)?;
                self.push(ValType::I32);
            }
            MemoryInit { dataidx } => {
                self.need_mem()?;
                if !self.has_data_count {
                    return Err(self.err("memory.init requires data count section"));
                }
                if *dataidx as usize >= self.m.datas.len() {
                    return Err(self.err("data index out of range"));
                }
                self.pop_expect(ValType::I32)?;
                self.pop_expect(ValType::I32)?;
                self.pop_expect(ValType::I32)?;
            }
            DataDrop(dataidx) => {
                if !self.has_data_count {
                    return Err(self.err("data.drop requires data count section"));
                }
                if *dataidx as usize >= self.m.datas.len() {
                    return Err(self.err("data index out of range"));
                }
            }
            MemoryCopy | MemoryFill => {
                self.need_mem()?;
                self.pop_expect(ValType::I32)?;
                self.pop_expect(ValType::I32)?;
                self.pop_expect(ValType::I32)?;
            }
            I32Const(_) => self.push(ValType::I32),
            I64Const(_) => self.push(ValType::I64),
            F32Const(_) => self.push(ValType::F32),
            F64Const(_) => self.push(ValType::F64),
            RefNull(rt) => self.push(rt.valtype()),
            RefIsNull => {
                let t = self.pop()?;
                if let VType::Known(v) = t {
                    if !is_ref(&v) {
                        return Err(self.err("ref.is_null on non-reference"));
                    }
                }
                self.push(ValType::I32);
            }
            RefFunc(f) => {
                if *f as usize >= self.nfuncs || !self.declared.contains(f) {
                    return Err(self.err("undeclared function reference"));
                }
                self.push(ValType::FuncRef);
            }
            _ => self.numeric(op)?,
        }
        Ok(())
    }

    fn table(&self, t: u32) -> Result<(), Error> {
        if t as usize >= self.ntables {
            return Err(self.err("table index out of range"));
        }
        Ok(())
    }

    fn need_mem(&self) -> Result<(), Error> {
        if self.nmems == 0 {
            return Err(self.err("memory op without memory"));
        }
        Ok(())
    }

    /// (pops in stack order, optional push) for every numeric op.
    fn numeric(&mut self, op: &Op) -> Result<(), Error> {
        use Op::*;
        use ValType::*;
        let (pops, push): (&[ValType], Option<ValType>) = match op {
            I32Eqz => (&[I32], Some(I32)),
            I32Eq | I32Ne | I32LtS | I32LtU | I32GtS | I32GtU | I32LeS | I32LeU | I32GeS
            | I32GeU | I32Add | I32Sub | I32Mul | I32DivS | I32DivU | I32RemS | I32RemU
            | I32And | I32Or | I32Xor | I32Shl | I32ShrS | I32ShrU | I32Rotl | I32Rotr => {
                (&[I32, I32], Some(I32))
            }
            I32Clz | I32Ctz | I32Popcnt | I32Extend8S | I32Extend16S => (&[I32], Some(I32)),
            I64Eqz => (&[I64], Some(I32)),
            I64Eq | I64Ne | I64LtS | I64LtU | I64GtS | I64GtU | I64LeS | I64LeU | I64GeS
            | I64GeU => (&[I64, I64], Some(I32)),
            I64Add | I64Sub | I64Mul | I64DivS | I64DivU | I64RemS | I64RemU | I64And | I64Or
            | I64Xor | I64Shl | I64ShrS | I64ShrU | I64Rotl | I64Rotr => (&[I64, I64], Some(I64)),
            I64Clz | I64Ctz | I64Popcnt | I64Extend8S | I64Extend16S | I64Extend32S => {
                (&[I64], Some(I64))
            }
            F32Eq | F32Ne | F32Lt | F32Gt | F32Le | F32Ge => (&[F32, F32], Some(I32)),
            F32Add | F32Sub | F32Mul | F32Div | F32Min | F32Max | F32Copysign => {
                (&[F32, F32], Some(F32))
            }
            F32Abs | F32Neg | F32Ceil | F32Floor | F32Trunc | F32Nearest | F32Sqrt => {
                (&[F32], Some(F32))
            }
            F64Eq | F64Ne | F64Lt | F64Gt | F64Le | F64Ge => (&[F64, F64], Some(I32)),
            F64Add | F64Sub | F64Mul | F64Div | F64Min | F64Max | F64Copysign => {
                (&[F64, F64], Some(F64))
            }
            F64Abs | F64Neg | F64Ceil | F64Floor | F64Trunc | F64Nearest | F64Sqrt => {
                (&[F64], Some(F64))
            }
            I32WrapI64 => (&[I64], Some(I32)),
            I32TruncF32S | I32TruncF32U | I32TruncSatF32S | I32TruncSatF32U => (&[F32], Some(I32)),
            I32TruncF64S | I32TruncF64U | I32TruncSatF64S | I32TruncSatF64U => (&[F64], Some(I32)),
            I64ExtendI32S | I64ExtendI32U => (&[I32], Some(I64)),
            I64TruncF32S | I64TruncF32U | I64TruncSatF32S | I64TruncSatF32U => (&[F32], Some(I64)),
            I64TruncF64S | I64TruncF64U | I64TruncSatF64S | I64TruncSatF64U => (&[F64], Some(I64)),
            F32ConvertI32S | F32ConvertI32U => (&[I32], Some(F32)),
            F32ConvertI64S | F32ConvertI64U => (&[I64], Some(F32)),
            F32DemoteF64 => (&[F64], Some(F32)),
            F64ConvertI32S | F64ConvertI32U => (&[I32], Some(F64)),
            F64ConvertI64S | F64ConvertI64U => (&[I64], Some(F64)),
            F64PromoteF32 => (&[F32], Some(F64)),
            I32ReinterpretF32 => (&[F32], Some(I32)),
            I64ReinterpretF64 => (&[F64], Some(I64)),
            F32ReinterpretI32 => (&[I32], Some(F32)),
            F64ReinterpretI64 => (&[I64], Some(F64)),
            _ => return Err(self.err("not a numeric op")),
        };
        for t in pops.iter().rev() {
            self.pop_expect(*t)?;
        }
        if let Some(t) = push {
            self.push(t);
        }
        Ok(())
    }
}
