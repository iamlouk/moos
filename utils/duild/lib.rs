//! duild (dhall build) library: load a variant dhall file, validate the build
//! graph, render `build/<variant-id>/build.ninja` (+ per-variant
//! compile_commands.json). Ninja executes; duild only renders.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use dhallrs::ast::Expr;
use dhallrs::{register_superset_builtins, Context};

#[derive(Debug)]
pub enum Error {
    Io(String),
    Dhall(String),
    Graph(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(m) => write!(f, "IO error: {}", m),
            Error::Dhall(m) => write!(f, "dhall error: {}", m),
            Error::Graph(m) => write!(f, "build graph error: {}", m),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub exe: String,
    pub args: Vec<String>,
    /// Working directory for this step, relative to build/<id>/ (or absolute).
    /// Ninja runs every command from build/<id>/, so a step that needs another
    /// cwd renders as `( cd <dir> && <argv> )` — the subshell keeps the dir
    /// relative to build/<id>/ even when the target chains several steps.
    pub dir: Option<String>,
}

/// A dependency edge: the target it points at, reduced to what an edge needs.
/// Dhall has no recursive types, so a target cannot hold `List Target`; the
/// dhall side builds these with `duild.dep : Target -> Dep`, and `validate`
/// checks that each one still matches a target in the graph.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dep {
    pub name: String,
    pub outputs: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Target {
    pub name: String,
    pub deps: Vec<Dep>,
    pub inputs: Vec<String>,
    pub implicit_inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub cmd: Vec<Step>,
    pub on_error_stop: bool,
    pub env: Vec<(String, String)>,
    pub depfile: Option<String>,
    pub restat: bool,
    pub pool: Option<String>,
    pub description: Option<String>,
    pub compile_file: Option<String>,
    /// Run target: no outputs, console pool, always re-runs (snake, run, gdb)
    pub interactive: bool,
}

impl Target {
    /// A run target: rendered as a console-pool edge whose output is never
    /// created, so ninja re-runs it every time it is asked for.
    pub fn run_target(&self) -> bool {
        self.interactive
    }

    pub fn phony(&self) -> bool {
        self.outputs.is_empty() && !self.interactive
    }
}

#[derive(Clone, Debug)]
pub struct Variant {
    pub id: String,
    pub root_env: Vec<(String, String)>,
    pub targets: Vec<Target>,
    pub default: Vec<String>,
}

/// Build a dhallx context with superset + duild extensions + real fs/env I/O
pub fn duild_context() -> Context {
    let mut ctx = Context::new();
    register_superset_builtins(&mut ctx);
    dhallrs::extensions::register_duild_extensions(&mut ctx);
    ctx.set_env_lookup(|_ctx: &Context, name: &str| std::env::var(name).ok());
    ctx.set_fetch_import(dhallrs::extensions::fetch_local_import);
    ctx
}

/// Load + evaluate a variant dhall file into a validated Variant graph
pub fn load_variant(path: &str) -> Result<Variant, Error> {
    load_variant_full(path).map(|(v, _, _)| v)
}

/// Everything one evaluation of a variant file yields: the validated graph,
/// the canonical paths of every dhall file it transitively imported (the
/// inputs of the build.ninja regeneration edge), and the variant's `config`
/// record as JSON when it has one. `config` is the project's target schema,
/// not part of duild's `Variant`, so a minimal variant may omit it.
pub fn load_variant_full(path: &str) -> Result<(Variant, Vec<String>, Option<String>), Error> {
    let timing = std::env::var("DUILD_TIMING").is_ok();
    let t0 = std::time::Instant::now();
    let src = std::fs::read_to_string(path).map_err(|e| Error::Io(format!("{}: {}", path, e)))?;
    let ctx = duild_context();
    let node = ctx
        .parse(path, &src)
        .map_err(|e| Error::Dhall(format!("{}", e)))?;
    if timing {
        eprintln!("parse: {:?}", t0.elapsed());
    }
    let t1 = std::time::Instant::now();
    let node = ctx
        .resolve_imports(&node)
        .map_err(|e| Error::Dhall(format!("{}", e)))?;
    if timing {
        eprintln!("resolve: {:?}", t1.elapsed());
    }
    let t2 = std::time::Instant::now();
    ctx.typecheck(&node)
        .map_err(|e| Error::Dhall(format!("{}", e)))?;
    if timing {
        eprintln!("typecheck: {:?}", t2.elapsed());
    }
    let t3 = std::time::Instant::now();
    let value = ctx.normalize(&node);
    if timing {
        eprintln!("normalize: {:?}", t3.elapsed());
    }
    if let Some(e) = ctx.take_eval_error() {
        return Err(Error::Dhall(e));
    }
    let v = extract_variant(&value)?;
    validate(&v)?;
    // the config record is already evaluated, so emitting it here is free —
    // utils/dhallconf.py reads it instead of paying for a second evaluation
    let config = match field(&value, "config") {
        Ok(cfg) => Some(dhallrs::output::to_json(cfg).map_err(|e| Error::Dhall(format!("{}", e)))?),
        Err(_) => None,
    };
    if timing {
        eprintln!("total: {:?}", t0.elapsed());
    }
    Ok((v, ctx.imported_files(), config))
}

/// Evaluate a variant file and return its `config` record as JSON. The build
/// graph is never normalized, so this is cheap; `utils/dhallconf.py` uses it
/// to read the target config without depending on the duild build schema.
pub fn config_json(path: &str) -> Result<String, Error> {
    let src = std::fs::read_to_string(path).map_err(|e| Error::Io(format!("{}: {}", path, e)))?;
    let ctx = duild_context();
    let node = ctx
        .parse(path, &src)
        .map_err(|e| Error::Dhall(format!("{}", e)))?;
    let node = ctx
        .resolve_imports(&node)
        .map_err(|e| Error::Dhall(format!("{}", e)))?;
    ctx.typecheck(&node)
        .map_err(|e| Error::Dhall(format!("{}", e)))?;
    let value = ctx.normalize(&node);
    if let Some(e) = ctx.take_eval_error() {
        return Err(Error::Dhall(e));
    }
    let cfg = field(&value, "config")?;
    dhallrs::output::to_json(cfg).map_err(|e| Error::Dhall(format!("{}", e)))
}

/// Evaluate `(<generator>) (<arg>)` and return the resulting `Text`. Generated
/// files (config.def, moos.dts) are dhall functions over a target config, and
/// the config lives inside a variant file that uses the `duild/*` builtins, so
/// plain dhallx cannot produce them. `arg` is a dhall expression, resolved
/// against the repo root — e.g. `(./configs/variants/rv64-qemu.dhall).config`.
pub fn text_of(generator: &str, arg: &str) -> Result<String, Error> {
    let ctx = duild_context();
    let gen_src = std::fs::read_to_string(generator)
        .map_err(|e| Error::Io(format!("{}: {}", generator, e)))?;
    let gen_node = ctx
        .parse(generator, &gen_src)
        .map_err(|e| Error::Dhall(format!("{}", e)))?;
    let arg_node = ctx
        .parse("<arg>", arg)
        .map_err(|e| Error::Dhall(format!("{}", e)))?;
    let term = Expr::app(gen_node, arg_node, dhallrs::SLoc::unknown());
    let term = ctx
        .resolve_imports(&term)
        .map_err(|e| Error::Dhall(format!("{}", e)))?;
    ctx.typecheck(&term)
        .map_err(|e| Error::Dhall(format!("{}", e)))?;
    let value = ctx.normalize(&term);
    if let Some(e) = ctx.take_eval_error() {
        return Err(Error::Dhall(e));
    }
    dhallrs::output::to_text(&value).map_err(|e| Error::Dhall(format!("{}", e)))
}

// -- extraction from the normalized node --

fn field<'n>(node: &'n Expr, name: &str) -> Result<&'n Expr, Error> {
    let node = strip_annot(node);
    match node {
        Expr::Record { fields, .. } => fields
            .iter()
            .find(|(k, _)| &**k == name)
            .map(|(_, v)| v.as_ref())
            .ok_or_else(|| Error::Graph(format!("missing field `{}`", name))),
        _ => Err(Error::Graph(format!("expected record, got {}", node))),
    }
}

/// Strip a type annotation (`e : T` normalizes to Annot around the value)
fn strip_annot<'n>(node: &'n Expr) -> &'n Expr {
    match node {
        Expr::Annot { expr, .. } => strip_annot(expr),
        _ => node,
    }
}

fn as_text(node: &Expr) -> Result<String, Error> {
    let node = strip_annot(node);
    match node {
        Expr::Text { value: s, .. } => Ok(s.to_string()),
        _ => Err(Error::Graph(format!("expected Text, got {}", node))),
    }
}

fn as_bool(node: &Expr) -> Result<bool, Error> {
    let node = strip_annot(node);
    match node {
        Expr::Bool { value: b, .. } => Ok(*b),
        _ => Err(Error::Graph(format!("expected Bool, got {}", node))),
    }
}

fn as_list_text(node: &Expr) -> Result<Vec<String>, Error> {
    let node = strip_annot(node);
    match node {
        Expr::ListLiteral { elems, .. } => elems.iter().map(|e| as_text(e)).collect(),
        Expr::EmptyList { .. } => Ok(Vec::new()),
        _ => Err(Error::Graph(format!("expected List Text, got {}", node))),
    }
}

fn as_list_node(node: &Expr) -> Result<Vec<Rc<Expr>>, Error> {
    let node = strip_annot(node);
    match node {
        Expr::ListLiteral { elems, .. } => Ok(elems.iter().map(|e| Rc::new((**e).clone())).collect()),
        Expr::EmptyList { .. } => Ok(Vec::new()),
        _ => Err(Error::Graph(format!("expected list, got {}", node))),
    }
}

fn as_env(node: &Expr) -> Result<Vec<(String, String)>, Error> {
    let node = strip_annot(node);
    match node {
        Expr::Map { map: m, .. } => Ok(m
            .iter()
            .into_iter()
            .map(|(k, v)| {
                let key = match k {
                    dhallrs::map::MapKey::Text(t) => t.to_string(),
                    dhallrs::map::MapKey::Natural(n) => n.to_string(),
                };
                (key, as_text(&v).unwrap_or_else(|_| format!("{}", v)))
            })
            .collect()),
        _ => Err(Error::Graph(format!("expected Map (env), got {}", node))),
    }
}

fn as_optional_text(node: &Expr) -> Result<Option<String>, Error> {
    let node = strip_annot(node);
    match node {
        Expr::OptionalNone { .. } => Ok(None),
        Expr::OptionalSome { value: v, .. } => Ok(Some(as_text(v)?)),
        _ => Err(Error::Graph(format!(
            "expected Optional Text, got {}",
            node
        ))),
    }
}

fn as_on_error(node: &Expr) -> Result<bool, Error> {
    let node = strip_annot(node);
    match node {
        Expr::UnionLiteral { constructor, .. } => match &**constructor {
            "Stop" => Ok(true),
            "Continue" => Ok(false),
            other => Err(Error::Graph(format!(
                "unknown onError alternative {}",
                other
            ))),
        },
        _ => Err(Error::Graph(format!(
            "expected onError union, got {}",
            node
        ))),
    }
}

fn as_step(node: &Expr) -> Result<Step, Error> {
    Ok(Step {
        exe: as_text(field(node, "exe")?)?,
        args: as_list_text(field(node, "args")?)?,
        dir: as_optional_text(field(node, "dir")?)?,
    })
}

fn as_dep(node: &Expr) -> Result<Dep, Error> {
    Ok(Dep {
        name: as_text(field(node, "name")?)?,
        outputs: as_list_text(field(node, "outputs")?)?,
    })
}

fn as_target(node: &Expr) -> Result<Target, Error> {
    Ok(Target {
        name: as_text(field(node, "name")?)?,
        deps: as_list_node(field(node, "deps")?)?
            .iter()
            .map(|n| as_dep(n))
            .collect::<Result<Vec<_>, _>>()?,
        inputs: as_list_text(field(node, "inputs")?)?,
        implicit_inputs: as_list_text(field(node, "implicitInputs")?)?,
        outputs: as_list_text(field(node, "outputs")?)?,
        cmd: as_list_node(field(node, "cmd")?)?
            .iter()
            .map(|n| as_step(n))
            .collect::<Result<Vec<_>, _>>()?,
        on_error_stop: as_on_error(field(node, "onError")?)?,
        env: as_env(field(node, "env")?)?,
        depfile: as_optional_text(field(node, "depfile")?)?,
        restat: as_bool(field(node, "restat")?)?,
        pool: as_optional_text(field(node, "pool")?)?,
        description: as_optional_text(field(node, "description")?)?,
        compile_file: as_optional_text(field(node, "compileFile")?)?,
        interactive: as_bool(field(node, "interactive")?)?,
    })
}

fn extract_variant(node: &Expr) -> Result<Variant, Error> {
    let id = as_text(field(node, "id")?)?;
    let build = field(node, "build")?;
    let root_env = as_env(field(build, "rootEnv")?)?;
    let targets = as_list_node(field(build, "targets")?)?
        .iter()
        .map(|n| as_target(n))
        .collect::<Result<Vec<_>, _>>()?;
    let default = as_list_text(field(build, "default")?)?;
    Ok(Variant {
        id,
        root_env,
        targets,
        default,
    })
}

// -- validation --

fn validate(v: &Variant) -> Result<(), Error> {
    use std::collections::{HashMap, HashSet};
    let mut names = HashSet::new();
    let mut outputs = HashSet::new();
    for t in &v.targets {
        if !names.insert(&t.name) {
            return Err(Error::Graph(format!("duplicate target name `{}`", t.name)));
        }
        for o in &t.outputs {
            if !outputs.insert(o) {
                return Err(Error::Graph(format!("duplicate output `{}`", o)));
            }
        }
        if t.interactive && (!t.outputs.is_empty() || t.cmd.is_empty()) {
            return Err(Error::Graph(format!(
                "target `{}`: interactive targets take no outputs and need a cmd",
                t.name
            )));
        }
    }
    let by_name: HashMap<&str, &Target> = v.targets.iter().map(|t| (t.name.as_str(), t)).collect();
    for t in &v.targets {
        for d in &t.deps {
            let Some(dep) = by_name.get(d.name.as_str()) else {
                return Err(Error::Graph(format!(
                    "target `{}`: dangling dep `{}`",
                    t.name, d.name
                )));
            };
            // a Dep carries the outputs of the target it was built from, so a
            // dep made from a stale copy of a target is caught here instead of
            // silently pointing at the wrong file
            if dep.outputs != d.outputs {
                return Err(Error::Graph(format!(
                    "target `{}`: dep `{}` was built from a different target \
                     (outputs {:?} vs {:?})",
                    t.name, d.name, d.outputs, dep.outputs
                )));
            }
        }
    }
    // cycle detection via DFS colors
    fn visit<'a>(
        name: &'a str,
        by_name: &HashMap<&'a str, &'a Target>,
        state: &mut HashMap<&'a str, u8>,
    ) -> Result<(), Error> {
        match state.get(name) {
            Some(2) => return Ok(()),
            Some(1) => return Err(Error::Graph(format!("dependency cycle at `{}`", name))),
            _ => {}
        }
        state.insert(name, 1);
        for d in &by_name[name].deps {
            visit(&d.name, by_name, state)?;
        }
        state.insert(name, 2);
        Ok(())
    }
    let mut state = HashMap::new();
    for t in &v.targets {
        visit(&t.name, &by_name, &mut state)?;
    }
    for d in &v.default {
        if !names.contains(d) {
            return Err(Error::Graph(format!("default target `{}` not found", d)));
        }
    }
    Ok(())
}

// -- ninja rendering --

/// Shell-quote one argv word
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Ninja expands `$` in a command line, so a literal one (a shell variable
/// reference, say) has to be doubled.
fn ninja_escape(s: &str) -> String {
    s.replace('$', "$$")
}

/// Render a step's argv as a shell command word sequence
fn render_argv(s: &Step) -> String {
    let mut out = sh_quote(&s.exe);
    for a in &s.args {
        out.push(' ');
        out.push_str(&sh_quote(a));
    }
    out
}

/// Render one step: `( cd <dir> && <argv> )` when it has a dir, then the env
/// prefix and the argv. The `cd` has to come first — `env ... cd <dir>` would
/// run `cd` as a program and leave the shell where it was. The subshell keeps
/// every step's `dir` relative to build/<id>/: a bare `cd` would be relative to
/// the previous step's cwd, so a target chaining two `stepIn "../.."` steps
/// would climb two levels above the repo.
fn render_step_with(s: &Step, env_prefix: &str) -> String {
    let argv = format!("{}{}", env_prefix, render_argv(s));
    match &s.dir {
        Some(dir) => format!("( cd {} && {} )", sh_quote(dir), argv),
        None => argv,
    }
}

/// Effective env of a target: rootEnv with the target's own env merged over
/// it (child wins — decision 10). Rendered as an `env K=V ...` prefix, where
/// the shell's last-assignment-wins gives the same semantics.
fn effective_env(v: &Variant, t: &Target) -> Vec<(String, String)> {
    let mut env = v.root_env.clone();
    for (k, val) in &t.env {
        env.retain(|(k2, _)| k2 != k);
        env.push((k.clone(), val.clone()));
    }
    env
}

/// The target's command line. Convention (decision 21): cmd args in dhall
/// are already relative to build/<id>/ (inputs spelled ../../path, outputs
/// bare). Stop joins with &&, Continue with ;
fn render_cmd_env(v: &Variant, t: &Target, with_env: bool) -> String {
    let env = if with_env {
        effective_env(v, t)
    } else {
        Vec::new()
    };
    let mut prefix = String::new();
    if !env.is_empty() {
        prefix.push_str("env");
        for (k, val) in &env {
            prefix.push(' ');
            prefix.push_str(&format!("{}={}", k, sh_quote(val)));
        }
        prefix.push(' ');
    }
    let steps: Vec<String> = t.cmd.iter().map(|s| render_step_with(s, &prefix)).collect();
    let sep = if t.on_error_stop { " && " } else { " ; " };
    steps.join(sep)
}

fn render_cmd(v: &Variant, t: &Target) -> String {
    render_cmd_env(v, t, true)
}

/// build/<id>/ -> repo root. Every path in a rendered recipe is relative to
/// the build dir, so this is the only prefix the renderer ever adds.
const UP: &str = "../..";

/// A repo-root-relative input as a path from build/<id>/; absolute inputs
/// (host tools such as the duild binary) are already unambiguous.
fn repo_path(input: &str) -> String {
    if Path::new(input).is_absolute() {
        input.to_string()
    } else {
        format!("{}/{}", UP, input)
    }
}

/// The duild binary as a recipe sees it. A duild that lives inside the
/// checkout is spelled relative to build/<id>/ so the manifest stays
/// relocatable; one installed elsewhere keeps its absolute path.
fn duild_command(repo_root: &Path) -> String {
    let exe = std::env::current_exe().ok();
    match exe.as_deref().and_then(|p| p.strip_prefix(repo_root).ok()) {
        Some(rel) => format!("{}/{}", UP, rel.display()),
        None => exe
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "duild".to_string()),
    }
}

/// Ninja rule name for a target: only `[A-Za-z0-9_.-]` is allowed, so path
/// separators and anything else become `_`; collisions get a numeric suffix.
fn rule_name(name: &str, used: &mut std::collections::HashSet<String>) -> String {
    let mut base = String::from("r_");
    base.extend(name.chars().map(|c| {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') {
            c
        } else {
            '_'
        }
    }));
    if used.insert(base.clone()) {
        return base;
    }
    let mut n = 2;
    loop {
        let cand = format!("{}_{}", base, n);
        if used.insert(cand.clone()) {
            return cand;
        }
        n += 1;
    }
}

/// Render build.ninja for the variant. Paths inside are relative to
/// build/<id>/ (ninja runs with -C build/<id>); repo-root-relative inputs are
/// rewritten with ../../
/// A path as ninja sees it (cwd = build/<id>/): repo files get the `../../`
/// prefix, anything outside the repo stays absolute.
fn ninja_path(repo_root: &Path, p: &str) -> String {
    match Path::new(p).strip_prefix(repo_root) {
        Ok(rel) => format!("../../{}", rel.display()),
        Err(_) => p.to_string(),
    }
}

/// The cmake-style regeneration edge: build.ninja depends on every dhall file
/// the variant imported, so a bare `ninja` re-renders instead of building from
/// a stale graph. `generator = 1` marks it as the manifest's own rule (ninja
/// reloads after running it and keeps it out of `all`/`clean`); `restat = 1`
/// keeps an unchanged manifest from triggering a full rebuild.
fn render_regen_edge(out: &mut String, regen: &Regen) {
    out.push_str("rule rerender\n");
    out.push_str(&format!(
        "  command = {}\n",
        ninja_escape(&format!(
            "{} --root {} render {}",
            sh_quote(&duild_command(regen.repo_root)),
            sh_quote(UP),
            sh_quote(&ninja_path(regen.repo_root, regen.variant)),
        )),
    ));
    out.push_str("  description = re-render build.ninja (dhall changed)\n");
    out.push_str("  generator = 1\n");
    out.push_str("  restat = 1\n\n");
    let inputs: Vec<String> = regen
        .inputs
        .iter()
        .map(|i| ninja_path(regen.repo_root, i))
        .collect();
    out.push_str("build build.ninja: rerender");
    for i in &inputs {
        out.push(' ');
        out.push_str(i);
    }
    out.push_str("\n\n");
}

/// What the build.ninja regeneration edge needs: the variant file, every
/// dhall file it imported, and the repo root (for relative paths).
pub struct Regen<'a> {
    pub variant: &'a str,
    pub inputs: &'a [String],
    pub repo_root: &'a Path,
}

pub fn render_ninja(v: &Variant, regen: &Regen) -> String {
    let mut out = String::new();
    out.push_str("# generated by duild — do not edit\n\n");
    render_regen_edge(&mut out, regen);
    // ninja rule names are limited to [A-Za-z0-9_.-]; target names are paths
    let mut used = std::collections::HashSet::new();
    let rules: std::collections::HashMap<&str, String> = v
        .targets
        .iter()
        .filter(|t| !t.cmd.is_empty())
        .map(|t| (t.name.as_str(), rule_name(&t.name, &mut used)))
        .collect();
    for t in &v.targets {
        if t.cmd.is_empty() {
            continue;
        }
        out.push_str(&format!("rule {}\n", rules[t.name.as_str()]));
        out.push_str(&format!(
            "  command = {}\n",
            ninja_escape(&render_cmd(v, t))
        ));
        if let Some(d) = &t.description {
            out.push_str(&format!("  description = {}\n", d));
        }
        if t.interactive {
            // the console pool hands the terminal straight to the child: an
            // interactive guest needs stdin/stdout, not ninja's buffering
            out.push_str("  pool = console\n");
        }
        out.push('\n');
    }
    for t in &v.targets {
        if t.phony() {
            let deps: Vec<&str> = t.deps.iter().map(|d| d.name.as_str()).collect();
            out.push_str(&format!("build {}: phony {}\n", t.name, deps.join(" ")));
            continue;
        }
        // a run target's edge is named after the target and never creates the
        // file, so ninja re-runs it every time it is requested
        let outs: Vec<String> = if t.interactive {
            vec![t.name.clone()]
        } else {
            t.outputs.iter().map(|o| o.clone()).collect()
        };
        let mut deps: Vec<String> = t.deps.iter().map(|d| d.name.clone()).collect();
        deps.extend(t.inputs.iter().map(|i| repo_path(i)));
        let impls: Vec<String> = t.implicit_inputs.iter().map(|i| repo_path(i)).collect();
        let mut edge = format!("build {}: {}", outs.join(" "), rules[t.name.as_str()]);
        if !deps.is_empty() {
            edge.push_str(&format!(" {}", deps.join(" ")));
        }
        if !impls.is_empty() {
            edge.push_str(&format!(" | {}", impls.join(" ")));
        }
        out.push_str(&edge);
        out.push('\n');
        if let Some(d) = &t.depfile {
            out.push_str(&format!("  depfile = {}\n", d));
        }
        if t.restat {
            out.push_str("  restat = 1\n");
        }
        if let Some(p) = &t.pool {
            out.push_str(&format!("  pool = {}\n", p));
        }
        // name alias so deps can reference the target by name (when the name
        // is not itself one of the outputs)
        if !outs.iter().any(|o| o == &t.name) {
            out.push_str(&format!("build {}: phony {}\n", t.name, outs.join(" ")));
        }
    }
    if !v.default.is_empty() {
        out.push_str(&format!("\ndefault {}\n", v.default.join(" ")));
    }
    out
}

/// The compile_commands.json entry for a target: `directory` is the recipe's
/// own working directory (build/<id>/, or build/<id>/<step dir>) and `command`
/// is its argv, already spelled relative to that directory.
fn compile_entry(t: &Target, repo_root: &Path, variant_id: &str) -> (PathBuf, Step) {
    let step = &t.cmd[0];
    let build = repo_root.join("build").join(variant_id);
    let dir = match &step.dir {
        Some(d) if Path::new(d).is_absolute() => PathBuf::from(d),
        Some(d) => build.join(d),
        None => build,
    };
    (dir, step.clone())
}

/// Per-variant compile_commands.json entries (targets with compileFile set).
/// `directory` is the recipe's own working directory and `command` is its
/// argv, both already spelled relative to that directory — which is exactly
/// what clangd and utils/compdb.py resolve against.
pub fn render_compile_commands(v: &Variant, repo_root: &Path) -> Result<String, Error> {
    let mut entries = Vec::new();
    for t in &v.targets {
        let Some(file) = &t.compile_file else {
            continue;
        };
        if t.cmd.is_empty() || t.outputs.is_empty() {
            return Err(Error::Graph(format!(
                "target `{}` has compileFile but no cmd/outputs",
                t.name
            )));
        }
        let (dir, step) = compile_entry(t, repo_root, &v.id);
        // both spellings: `arguments` is the raw argv (what clangd and
        // utils/compdb.py use), `command` the shell-quoted one for tools that
        // only read that field
        let mut argv = vec![step.exe.clone()];
        argv.extend(step.args.iter().cloned());
        entries.push(serde_json::json!({
            "directory": dir.to_string_lossy(),
            "arguments": argv,
            "command": render_argv(&step),
            "file": file,
            "output": t.outputs[0],
        }));
    }
    Ok(serde_json::to_string_pretty(&entries).map_err(|e| Error::Io(format!("{}", e)))?)
}

/// Write `content` to `path` only when it differs (keeps ninja from
/// re-triggering on mtime bumps)
pub fn write_if_changed(path: &Path, content: &str) -> Result<(), Error> {
    if let Ok(old) = std::fs::read_to_string(path) {
        if old == content {
            return Ok(());
        }
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Error::Io(format!("{}", e)))?;
    }
    std::fs::write(path, content).map_err(|e| Error::Io(format!("{}: {}", path.display(), e)))
}

/// Render a variant into build/<id>/: build.ninja + compile_commands.json
pub fn render(variant_path: &str, repo_root: &Path) -> Result<Variant, Error> {
    let (v, mut inputs, config) = load_variant_full(variant_path)?;
    // the variant file itself is the root source, not one of its imports
    inputs.insert(0, variant_path.to_string());
    let dir = repo_root.join("build").join(&v.id);
    let ninja = render_ninja(
        &v,
        &Regen {
            variant: variant_path,
            inputs: &inputs,
            repo_root,
        },
    );
    write_if_changed(&dir.join("build.ninja"), &ninja)?;
    let cc = render_compile_commands(&v, repo_root)?;
    write_if_changed(&dir.join("compile_commands.json"), &format!("{}\n", cc))?;
    // always rewritten (not write_if_changed): utils/dhallconf.py uses its
    // mtime to decide whether the cached config is still trustworthy, and
    // nothing in the ninja graph reads it, so a needless write costs nothing
    if let Some(config) = config {
        let path = dir.join("config.json");
        std::fs::write(&path, format!("{}\n", config))
            .map_err(|e| Error::Io(format!("{}: {}", path.display(), e)))?;
    }
    Ok(v)
}

pub fn build_dir(repo_root: &Path, v: &Variant) -> PathBuf {
    repo_root.join("build").join(&v.id)
}

/// Point the root compile_commands.json at a variant's file: a relative
/// symlink, so clangd finds it from the repo root and it never goes stale
/// (duild rewrites build/<id>/compile_commands.json on every render).
pub fn compdb(variant_path: &str, repo_root: &Path) -> Result<String, Error> {
    let v = render(variant_path, repo_root)?;
    let target = PathBuf::from("build")
        .join(&v.id)
        .join("compile_commands.json");
    let link = repo_root.join("compile_commands.json");
    // replace whatever is there: an old symlink, or a regular file left behind
    // by the previous concatenating implementation
    if std::fs::symlink_metadata(&link).is_ok() {
        std::fs::remove_file(&link).map_err(|e| Error::Io(format!("{}: {}", link.display(), e)))?;
    }
    std::os::unix::fs::symlink(&target, &link)
        .map_err(|e| Error::Io(format!("{}: {}", link.display(), e)))?;
    Ok(format!("compile_commands.json -> {}", target.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_variant() -> Variant {
        Variant {
            id: "test-release".to_string(),
            root_env: vec![("ROOT".to_string(), "1".to_string())],
            targets: vec![
                Target {
                    name: "all".to_string(),
                    deps: vec![Dep {
                        name: "app".to_string(),
                        outputs: vec!["app".to_string()],
                    }],
                    ..Default::default()
                },
                Target {
                    name: "app".to_string(),
                    deps: vec![Dep {
                        name: "obj".to_string(),
                        outputs: vec!["main.o".to_string()],
                    }],
                    inputs: vec!["main.cc".to_string()],
                    outputs: vec!["app".to_string()],
                    cmd: vec![Step {
                        dir: None,
                        exe: "clang++".to_string(),
                        args: vec![
                            "-o".to_string(),
                            "app".to_string(),
                            "../../main.cc".to_string(),
                        ],
                    }],
                    on_error_stop: true,
                    env: vec![("CXX".to_string(), "clang++".to_string())],
                    description: Some("link app".to_string()),
                    compile_file: Some("main.cc".to_string()),
                    ..Default::default()
                },
                Target {
                    name: "obj".to_string(),
                    inputs: vec!["main.cc".to_string()],
                    outputs: vec!["main.o".to_string()],
                    cmd: vec![Step {
                        dir: None,
                        exe: "clang++".to_string(),
                        args: vec![
                            "-c".to_string(),
                            "../../main.cc".to_string(),
                            "-o".to_string(),
                            "main.o".to_string(),
                        ],
                    }],
                    depfile: Some("main.o.d".to_string()),
                    ..Default::default()
                },
            ],
            default: vec!["all".to_string()],
        }
    }

    #[test]
    fn validate_ok_and_errors() {
        assert!(validate(&fixture_variant()).is_ok());
        let mut v = fixture_variant();
        v.targets.push(v.targets[0].clone());
        assert!(validate(&v)
            .unwrap_err()
            .to_string()
            .contains("duplicate target"));
        let mut v = fixture_variant();
        v.targets[0].deps = vec![Dep {
            name: "nope".to_string(),
            outputs: vec![],
        }];
        assert!(validate(&v)
            .unwrap_err()
            .to_string()
            .contains("dangling dep"));
        // a dep built from a stale copy of a target is caught by its outputs
        let mut v = fixture_variant();
        v.targets[0].deps[0].outputs = vec!["stale".to_string()];
        assert!(validate(&v)
            .unwrap_err()
            .to_string()
            .contains("built from a different target"));
        let mut v = fixture_variant();
        v.targets[0].deps = vec![Dep {
            name: "obj".to_string(),
            outputs: vec!["main.o".to_string()],
        }];
        v.targets[2].deps = vec![Dep {
            name: "all".to_string(),
            outputs: vec![],
        }];
        assert!(validate(&v).unwrap_err().to_string().contains("cycle"));
    }

    #[test]
    fn render_ninja_shape() {
        let v = fixture_variant();
        let n = render_ninja(
            &v,
            &Regen {
                variant: "v.dhall",
                inputs: &[],
                repo_root: Path::new("/r"),
            },
        );
        // rootEnv ROOT=1 merged under the target's own env (child wins)
        assert!(n.contains("rule r_app\n  command = env ROOT='1' CXX='clang++' 'clang++' '-o' 'app' '../../main.cc'"));
        assert!(n.contains("build app: r_app obj ../../main.cc\n"));
        assert!(n.contains("build all: phony app"));
        assert!(n.contains("  depfile = main.o.d"));
        assert!(n.contains("default all"));
    }

    #[test]
    fn root_env_child_wins() {
        let mut v = fixture_variant();
        v.root_env
            .push(("CXX".to_string(), "root-clang".to_string()));
        let t = v.targets.iter().find(|t| t.name == "app").unwrap();
        let env = effective_env(&v, t);
        let cxx = env.iter().find(|(k, _)| k == "CXX").unwrap();
        assert_eq!(cxx.1, "clang++"); // target's own CXX overrides root's
        assert!(env.iter().any(|(k, val)| k == "ROOT" && val == "1"));
    }

    #[test]
    fn compile_commands_uses_step_dir() {
        let mut v = fixture_variant();
        let mut t = v.targets[1].clone(); // app: give it a working directory
        t.cmd = vec![Step {
            exe: "/opt/llvm/bin/clang".to_string(),
            args: vec![
                "-c".to_string(),
                "main.cc".to_string(),
                "-o".to_string(),
                "/repo/build/test-release/app".to_string(),
            ],
            dir: Some("/repo/kernel".to_string()),
        }];
        v.targets[1] = t;
        let root = Path::new("/repo");
        let cc = render_compile_commands(&v, root).unwrap();
        assert!(cc.contains("\"directory\": \"/repo/kernel\""));
        assert!(cc.contains(
            "\"command\": \"'/opt/llvm/bin/clang' '-c' 'main.cc' '-o' '/repo/build/test-release/app'\""
        ));
        assert!(cc.contains("\"file\": \"main.cc\""));
    }

    #[test]
    fn compile_commands_resolves_relative_step_dir() {
        let mut v = fixture_variant();
        let mut t = v.targets[1].clone();
        t.cmd = vec![Step {
            exe: "clang".to_string(),
            args: vec!["-c".to_string(), "main.cc".to_string()],
            dir: Some("kernel".to_string()),
        }];
        v.targets[1] = t;
        let cc = render_compile_commands(&v, Path::new("/repo")).unwrap();
        // a step dir is relative to build/<id>/, like every other path
        assert!(cc.contains("\"directory\": \"/repo/build/test-release/kernel\""));
    }

    #[test]
    fn render_step_prefixes_cd_for_dir() {
        let s = Step {
            exe: "clang".to_string(),
            args: vec!["-c".to_string(), "a.cc".to_string()],
            dir: Some("/repo/kernel".to_string()),
        };
        assert_eq!(
            render_step_with(&s, ""),
            "( cd '/repo/kernel' && 'clang' '-c' 'a.cc' )"
        );
        let s = Step { dir: None, ..s };
        assert_eq!(render_step_with(&s, ""), "'clang' '-c' 'a.cc'");
    }

    /// A step dir is relative to build/<id>/, not to the previous step's cwd:
    /// chaining two `stepIn "../.."` steps must not climb out of the repo.
    #[test]
    fn chained_step_dirs_do_not_accumulate() {
        let mut v = fixture_variant();
        let mut t = v.targets[1].clone();
        let step = Step {
            exe: "sh".to_string(),
            args: vec!["-c".to_string(), "true".to_string()],
            dir: Some("../..".to_string()),
        };
        t.cmd = vec![step.clone(), step];
        v.targets[1] = t;
        let cmd = render_cmd_env(&v, &v.targets[1], false);
        assert_eq!(
            cmd,
            "( cd '../..' && 'sh' '-c' 'true' ) && ( cd '../..' && 'sh' '-c' 'true' )"
        );
    }

    #[test]
    fn ninja_escape_doubles_dollars() {
        assert_eq!(
            ninja_escape("exec \"${QEMU:-qemu}\""),
            "exec \"$${QEMU:-qemu}\""
        );
        assert_eq!(ninja_escape("plain"), "plain");
    }

    #[test]
    fn render_compile_commands_shape() {
        let v = fixture_variant();
        let root = Path::new("/repo");
        let cc = render_compile_commands(&v, root).unwrap();
        // the recipe's cwd is the build dir, and every path in the entry is
        // spelled relative to it
        assert!(cc.contains("\"directory\": \"/repo/build/test-release\""));
        assert!(cc.contains("\"file\": \"main.cc\""));
        assert!(cc.contains("\"output\": \"app\""));
        // `arguments` is the raw argv, `command` the shell-quoted spelling
        assert!(cc.contains("\"arguments\": [\n      \"clang++\","));
        assert!(cc.contains("\"command\": \"'clang++' '-o' 'app' '../../main.cc'\""));
    }

    #[test]
    fn paths_are_relative_to_the_build_dir() {
        let root = Path::new("/repo");
        // repo files get the ../../ prefix, absolute paths are left alone
        assert_eq!(ninja_path(root, "/repo/kernel/a.cc"), "../../kernel/a.cc");
        assert_eq!(
            ninja_path(root, "/opt/llvm/bin/clang"),
            "/opt/llvm/bin/clang"
        );
        assert_eq!(repo_path("kernel/a.cc"), "../../kernel/a.cc");
        assert_eq!(repo_path("/opt/llvm/bin/clang"), "/opt/llvm/bin/clang");
    }

    #[test]
    fn write_if_changed_only_writes_on_diff() {
        let dir = std::env::temp_dir().join(format!("duild-wic-{}", std::process::id()));
        let p = dir.join("f.txt");
        write_if_changed(&p, "a").unwrap();
        let m1 = std::fs::metadata(&p).unwrap().modified().unwrap();
        write_if_changed(&p, "a").unwrap();
        let m2 = std::fs::metadata(&p).unwrap().modified().unwrap();
        assert_eq!(m1, m2);
        write_if_changed(&p, "b").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "b");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
