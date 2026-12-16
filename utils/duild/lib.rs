//! duild (dhall build) library: load a variant dhall file, validate the build
//! graph, render `build/<variant-id>/build.ninja` (+ per-variant
//! compile_commands.json). Ninja executes; duild only renders.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use dhallrs::ast::Expr;
use dhallrs::{register_superset_builtins, Context};

/// Where every variant's manifest lives: `<repo>/build/<id>/`.
pub const BUILD_DIR: &str = "build";

/// The one pool ninja defines itself; duild declares no others.
const CONSOLE_POOL: &str = "console";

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
    /// No outputs and not a run target: rendered as a bare `phony` edge.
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

/// Read a dhall source. A misspelled variant id used to surface as a bare
/// `No such file or directory`, so the sibling `.dhall` files are listed.
fn read_source(path: &str) -> Result<String, Error> {
    match std::fs::read_to_string(path) {
        Ok(src) => Ok(src),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let dir = Path::new(path).parent().unwrap_or_else(|| Path::new("."));
            let mut siblings: Vec<String> = std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|d| d.file_name().to_string_lossy().into_owned())
                .filter(|n| n.ends_with(".dhall"))
                .collect();
            siblings.sort();
            let have = if siblings.is_empty() {
                format!("no .dhall files in {}", dir.display())
            } else {
                format!("{} holds: {}", dir.display(), siblings.join(", "))
            };
            Err(Error::Io(format!(
                "{}: no such file ({}); wrong path or misspelled variant id?",
                path, have
            )))
        }
        Err(e) => Err(Error::Io(format!("{}: {}", path, e))),
    }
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
/// the inputs of the build.ninja regeneration edge (the canonical paths of
/// every dhall file it transitively imported, plus every directory a
/// `duild/fs/glob` walked — adding a source file there changes the graph
/// without changing any dhall file), and the variant's `config` record as
/// JSON when it has one. `config` is the project's target schema, not part
/// of duild's `Variant`, so a minimal variant may omit it.
pub fn load_variant_full(path: &str) -> Result<(Variant, Vec<String>, Option<String>), Error> {
    let timing = std::env::var("DUILD_TIMING").is_ok();
    let t0 = std::time::Instant::now();
    let src = read_source(path)?;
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
    ctx.typecheck_rc(&node)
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
    let config = match opt_field(&value, "config", "variant")? {
        Some(cfg) => {
            Some(dhallrs::output::to_json(cfg).map_err(|e| Error::Dhall(format!("{}", e)))?)
        }
        None => None,
    };
    if timing {
        eprintln!("total: {:?}", t0.elapsed());
    }
    let mut inputs = ctx.imported_files();
    inputs.extend(ctx.glob_dirs());
    Ok((v, inputs, config))
}

/// Evaluate a variant file and return its `config` record as JSON.
/// `utils/dhallconf.py` uses it to read the target config without depending on
/// the duild build schema.
///
/// This evaluates the whole variant — `build = moosk.mkBuild {...}` included —
/// because `normalize` is strict in record fields, so projecting `config`
/// first would need a lazy normalizer. That costs ~0.5 s, and `dhallconf.py`
/// reads the `config.json` that `render` writes instead, so this is only the
/// fallback for a stale cache.
pub fn config_json(path: &str) -> Result<String, Error> {
    let src = read_source(path)?;
    let ctx = duild_context();
    let node = ctx
        .parse(path, &src)
        .map_err(|e| Error::Dhall(format!("{}", e)))?;
    let node = ctx
        .resolve_imports(&node)
        .map_err(|e| Error::Dhall(format!("{}", e)))?;
    ctx.typecheck_rc(&node)
        .map_err(|e| Error::Dhall(format!("{}", e)))?;
    let value = ctx.normalize(&node);
    if let Some(e) = ctx.take_eval_error() {
        return Err(Error::Dhall(e));
    }
    let cfg = field(&value, "config", "variant")?;
    dhallrs::output::to_json(cfg).map_err(|e| Error::Dhall(format!("{}", e)))
}

/// Evaluate `(<generator>) (<arg>)` and return the resulting `Text`. Generated
/// files (config.def, moos.dts) are dhall functions over a target config, and
/// the config lives inside a variant file that uses the `duild/*` builtins, so
/// plain dhallx cannot produce them. `arg` is a dhall expression, resolved
/// against the repo root — e.g. `(./configs/variants/rv64-qemu.dhall).config`.
pub fn text_of(generator: &str, arg: &str) -> Result<String, Error> {
    text_of_with_deps(generator, arg).map(|(text, _)| text)
}

/// `text_of`, plus the canonical paths of every dhall file the generator and
/// its argument transitively imported and every directory a `duild/fs/glob`
/// walked. A generated target declares these as a ninja depfile instead of
/// hand-maintaining its `inputs` list.
pub fn text_of_with_deps(generator: &str, arg: &str) -> Result<(String, Vec<String>), Error> {
    let ctx = duild_context();
    let gen_src = read_source(generator)?;
    let gen_node = ctx
        .parse(generator, &gen_src)
        .map_err(|e| Error::Dhall(format!("{}", e)))?;
    let arg_node = ctx
        .parse("<arg>", arg)
        .map_err(|e| Error::Dhall(format!("generator `{}` argument: {}", generator, e)))?;
    let term = Expr::app(gen_node, arg_node, dhallrs::SLoc::unknown());
    let term = ctx
        .resolve_imports(&term)
        .map_err(|e| Error::Dhall(format!("{}", e)))?;
    ctx.typecheck_rc(&term).map_err(|e| {
        Error::Dhall(format!(
            "generator `{}` applied to `{}`: {}",
            generator, arg, e
        ))
    })?;
    let value = ctx.normalize(&term);
    if let Some(e) = ctx.take_eval_error() {
        return Err(Error::Dhall(format!("generator `{}`: {}", generator, e)));
    }
    // a generator that returns a record or a Natural would otherwise become a
    // truncated/empty generated file
    let text = dhallrs::output::to_text(&value)
        .map_err(|e| Error::Dhall(format!("generator `{}`: {}", generator, e)))?;
    // The generator is read directly rather than imported, so it is not in
    // `imported_files`; its own imports are.
    let mut deps = vec![generator.to_string()];
    deps.extend(ctx.imported_files());
    deps.extend(ctx.glob_dirs());
    Ok((text, deps))
}

// -- extraction from the normalized node --
//
// Every node reaching these functions is normalized, and `normalize` erases
// `Annot` (dhallx/eval.rs), so no annotation stripping is needed here.

/// The fields each dhall record type declares. The dhall type is the contract:
/// a field the renderer does not read would be silently dropped, so an unknown
/// one is an error rather than a no-op.
const VARIANT_FIELDS: &[&str] = &["id", "config", "toolchains", "build"];
const BUILD_FIELDS: &[&str] = &["rootEnv", "targets", "default"];
const TARGET_FIELDS: &[&str] = &[
    "name",
    "deps",
    "inputs",
    "implicitInputs",
    "outputs",
    "cmd",
    "onError",
    "env",
    "depfile",
    "restat",
    "pool",
    "description",
    "compileFile",
    "interactive",
];
const STEP_FIELDS: &[&str] = &["exe", "args", "dir"];
const DEP_FIELDS: &[&str] = &["name", "outputs"];

/// Reject a record carrying a field the renderer does not understand. Missing
/// fields are `field`'s job; this only guards the other direction.
fn expect_fields(node: &Expr, want: &[&str], ctx: &str) -> Result<(), Error> {
    let Expr::Record { fields, .. } = node else {
        return Err(Error::Graph(format!(
            "{}: expected record, got {}",
            ctx, node
        )));
    };
    match fields.iter().find(|(k, _)| !want.contains(&&**k)) {
        Some((k, _)) => Err(Error::Graph(format!("{}: unknown field `{}`", ctx, k))),
        None => Ok(()),
    }
}

/// `ctx` names the record being read, so a renamed field says which of the
/// hundreds of targets it is missing from.
fn field<'n>(node: &'n Expr, name: &str, ctx: &str) -> Result<&'n Expr, Error> {
    opt_field(node, name, ctx)?
        .ok_or_else(|| Error::Graph(format!("{}: missing field `{}`", ctx, name)))
}

/// The field's value, or `None` when the record does not carry it. A caller
/// that treats an absent field as a default has to say so here, instead of
/// swallowing every error the way `if let Ok(_) = field(..)` does.
fn opt_field<'n>(node: &'n Expr, name: &str, ctx: &str) -> Result<Option<&'n Expr>, Error> {
    match node {
        Expr::Record { fields, .. } => Ok(fields
            .iter()
            .find(|(k, _)| &**k == name)
            .map(|(_, v)| v.as_ref())),
        _ => Err(Error::Graph(format!(
            "{}: expected record, got {}",
            ctx, node
        ))),
    }
}

fn as_text(node: &Expr, ctx: &str) -> Result<String, Error> {
    match node {
        Expr::Text { value: s, .. } => Ok(s.to_string()),
        _ => Err(Error::Graph(format!(
            "{}: expected Text, got {}",
            ctx, node
        ))),
    }
}

fn as_bool(node: &Expr, ctx: &str) -> Result<bool, Error> {
    match node {
        Expr::Bool { value: b, .. } => Ok(*b),
        _ => Err(Error::Graph(format!(
            "{}: expected Bool, got {}",
            ctx, node
        ))),
    }
}

fn as_list_text(node: &Expr, ctx: &str) -> Result<Vec<String>, Error> {
    match node {
        Expr::ListLiteral { elems, .. } => elems.iter().map(|e| as_text(e, ctx)).collect(),
        Expr::EmptyList { .. } => Ok(Vec::new()),
        _ => Err(Error::Graph(format!(
            "{}: expected List Text, got {}",
            ctx, node
        ))),
    }
}

fn as_list_node(node: &Expr, ctx: &str) -> Result<Vec<Rc<Expr>>, Error> {
    match node {
        Expr::ListLiteral { elems, .. } => {
            Ok(elems.iter().map(|e| Rc::new((**e).clone())).collect())
        }
        Expr::EmptyList { .. } => Ok(Vec::new()),
        _ => Err(Error::Graph(format!(
            "{}: expected list, got {}",
            ctx, node
        ))),
    }
}

/// An `Env` is a `Map Text Text`: a non-Text value used to be printed into the
/// env instead of failing, which silently handed a malformed `env K=V` to the
/// shell.
fn as_env(node: &Expr, ctx: &str) -> Result<Vec<(String, String)>, Error> {
    match node {
        Expr::Map { map: m, .. } => m
            .iter()
            .into_iter()
            .map(|(k, v)| {
                let key = match k {
                    dhallrs::map::MapKey::Text(t) => t.to_string(),
                    dhallrs::map::MapKey::Natural(n) => n.to_string(),
                };
                let val = as_text(&v, &format!("{}: env `{}`", ctx, key))?;
                Ok((key, val))
            })
            .collect(),
        _ => Err(Error::Graph(format!(
            "{}: expected Map Text Text (env), got {}",
            ctx, node
        ))),
    }
}

fn as_optional_text(node: &Expr, ctx: &str) -> Result<Option<String>, Error> {
    match node {
        Expr::OptionalNone { .. } => Ok(None),
        Expr::OptionalSome { value: v, .. } => Ok(Some(as_text(v, ctx)?)),
        _ => Err(Error::Graph(format!(
            "{}: expected Optional Text, got {}",
            ctx, node
        ))),
    }
}

fn as_on_error(node: &Expr, ctx: &str) -> Result<bool, Error> {
    match node {
        Expr::UnionLiteral { constructor, .. } => match &**constructor {
            "Stop" => Ok(true),
            "Continue" => Ok(false),
            other => Err(Error::Graph(format!(
                "{}: unknown onError alternative `{}` (expected `Stop` or `Continue`)",
                ctx, other
            ))),
        },
        _ => Err(Error::Graph(format!(
            "{}: expected onError union `< Stop | Continue >`, got {}",
            ctx, node
        ))),
    }
}

// every field accessor names the record and the field, so a mistyped dhall
// value points at the field rather than at whatever the renderer did later

fn text_field(node: &Expr, name: &str, ctx: &str) -> Result<String, Error> {
    as_text(field(node, name, ctx)?, &field_ctx(ctx, name))
}

fn bool_field(node: &Expr, name: &str, ctx: &str) -> Result<bool, Error> {
    as_bool(field(node, name, ctx)?, &field_ctx(ctx, name))
}

fn list_text_field(node: &Expr, name: &str, ctx: &str) -> Result<Vec<String>, Error> {
    as_list_text(field(node, name, ctx)?, &field_ctx(ctx, name))
}

fn list_node_field(node: &Expr, name: &str, ctx: &str) -> Result<Vec<Rc<Expr>>, Error> {
    as_list_node(field(node, name, ctx)?, &field_ctx(ctx, name))
}

fn env_field(node: &Expr, name: &str, ctx: &str) -> Result<Vec<(String, String)>, Error> {
    as_env(field(node, name, ctx)?, &field_ctx(ctx, name))
}

fn optional_text_field(node: &Expr, name: &str, ctx: &str) -> Result<Option<String>, Error> {
    as_optional_text(field(node, name, ctx)?, &field_ctx(ctx, name))
}

fn on_error_field(node: &Expr, name: &str, ctx: &str) -> Result<bool, Error> {
    as_on_error(field(node, name, ctx)?, &field_ctx(ctx, name))
}

fn field_ctx(ctx: &str, name: &str) -> String {
    format!("{}: field `{}`", ctx, name)
}

fn as_step(node: &Expr, ctx: &str) -> Result<Step, Error> {
    expect_fields(node, STEP_FIELDS, ctx)?;
    Ok(Step {
        exe: text_field(node, "exe", ctx)?,
        args: list_text_field(node, "args", ctx)?,
        dir: optional_text_field(node, "dir", ctx)?,
    })
}

fn as_dep(node: &Expr, ctx: &str) -> Result<Dep, Error> {
    expect_fields(node, DEP_FIELDS, ctx)?;
    Ok(Dep {
        name: text_field(node, "name", ctx)?,
        outputs: list_text_field(node, "outputs", ctx)?,
    })
}

fn as_target(node: &Expr) -> Result<Target, Error> {
    let name = text_field(node, "name", "target")?;
    let ctx = format!("target `{}`", name);
    expect_fields(node, TARGET_FIELDS, &ctx)?;
    Ok(Target {
        name,
        deps: list_node_field(node, "deps", &ctx)?
            .iter()
            .enumerate()
            .map(|(i, n)| as_dep(n, &format!("{} dep {}", ctx, i)))
            .collect::<Result<Vec<_>, _>>()?,
        inputs: list_text_field(node, "inputs", &ctx)?,
        implicit_inputs: list_text_field(node, "implicitInputs", &ctx)?,
        outputs: list_text_field(node, "outputs", &ctx)?,
        cmd: list_node_field(node, "cmd", &ctx)?
            .iter()
            .enumerate()
            .map(|(i, n)| as_step(n, &format!("{} step {}", ctx, i)))
            .collect::<Result<Vec<_>, _>>()?,
        on_error_stop: on_error_field(node, "onError", &ctx)?,
        env: env_field(node, "env", &ctx)?,
        depfile: optional_text_field(node, "depfile", &ctx)?,
        restat: bool_field(node, "restat", &ctx)?,
        pool: optional_text_field(node, "pool", &ctx)?,
        description: optional_text_field(node, "description", &ctx)?,
        compile_file: optional_text_field(node, "compileFile", &ctx)?,
        interactive: bool_field(node, "interactive", &ctx)?,
    })
}

fn extract_variant(node: &Expr) -> Result<Variant, Error> {
    expect_fields(node, VARIANT_FIELDS, "variant")?;
    let id = text_field(node, "id", "variant")?;
    let build = field(node, "build", "variant")?;
    let ctx = "variant build";
    expect_fields(build, BUILD_FIELDS, ctx)?;
    let root_env = env_field(build, "rootEnv", ctx)?;
    let targets = list_node_field(build, "targets", ctx)?
        .iter()
        .map(|n| as_target(n))
        .collect::<Result<Vec<_>, _>>()?;
    let default = list_text_field(build, "default", ctx)?;
    Ok(Variant {
        id,
        root_env,
        targets,
        default,
    })
}

// -- validation --

/// Ninja paths are spelled relative to `build/<id>/` (an absolute one made
/// ninja discard every depfile, which left the whole build permanently dirty),
/// so an absolute output/depfile is a config bug rather than a valid spelling.
fn not_absolute(p: &str) -> bool {
    !Path::new(p).is_absolute()
}

/// An env name usable in the rendered `K=V` assignment, which is NOT quoted.
fn env_key_ok(k: &str) -> bool {
    !k.is_empty()
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// `id` names `build/<id>/`, so it has to be exactly one path segment: `..`
/// would write outside `build/` and `a/b` would nest silently.
fn single_segment(id: &str) -> bool {
    let mut comps = Path::new(id).components();
    matches!(comps.next(), Some(std::path::Component::Normal(_))) && comps.next().is_none()
}

fn validate(v: &Variant) -> Result<(), Error> {
    use std::collections::{HashMap, HashSet};
    if !single_segment(&v.id) {
        return Err(Error::Graph(format!(
            "variant id `{}` must be a single path segment (it names {}/<id>/)",
            v.id, BUILD_DIR
        )));
    }
    // rootEnv is merged into every target's env assignment list, so its names
    // are as load-bearing as a target's own
    for (k, _) in &v.root_env {
        if !env_key_ok(k) {
            return Err(Error::Graph(format!(
                "variant rootEnv: env name `{}` is not a plain identifier",
                k
            )));
        }
    }
    let mut names = HashSet::new();
    let mut output_owner: HashMap<&str, &str> = HashMap::new();
    for t in &v.targets {
        if t.name.is_empty() {
            return Err(Error::Graph(
                "a target name is empty (it names the ninja edge)".to_string(),
            ));
        }
        if !names.insert(&t.name) {
            return Err(Error::Graph(format!("duplicate target name `{}`", t.name)));
        }
        for o in &t.outputs {
            if o.is_empty() {
                return Err(Error::Graph(format!(
                    "target `{}`: an output is the empty string",
                    t.name
                )));
            }
            if !not_absolute(o) {
                return Err(Error::Graph(format!(
                    "target `{}`: output `{}` is absolute; every manifest path is \
                     relative to {}/<id>/ so the checkout stays movable",
                    t.name, o, BUILD_DIR
                )));
            }
            if output_owner.insert(o.as_str(), t.name.as_str()).is_some() {
                return Err(Error::Graph(format!("duplicate output `{}`", o)));
            }
        }
        if let Some(d) = &t.depfile {
            if !not_absolute(d) {
                return Err(Error::Graph(format!(
                    "target `{}`: depfile `{}` is absolute; ninja discards a depfile \
                     whose target does not match the edge output",
                    t.name, d
                )));
            }
        }
        for (k, _) in &t.env {
            if !env_key_ok(k) {
                return Err(Error::Graph(format!(
                    "target `{}`: env name `{}` is not a plain identifier (it is rendered \
                     unquoted as `{}=...`)",
                    t.name, k, k
                )));
            }
        }
        if t.interactive && (!t.outputs.is_empty() || t.cmd.is_empty()) {
            return Err(Error::Graph(format!(
                "target `{}`: interactive targets take no outputs and need a cmd",
                t.name
            )));
        }
        if t.compile_file.is_some() && (t.cmd.is_empty() || t.outputs.is_empty()) {
            return Err(Error::Graph(format!(
                "target `{}` has compileFile but no cmd/outputs",
                t.name
            )));
        }
        // exactly one of "phony" / "has a recipe": a phony target's cmd would
        // be dropped, and a target with outputs but no cmd has no rule to run
        let phony = t.phony();
        let has_recipe = !t.cmd.is_empty();
        if phony && has_recipe {
            return Err(Error::Graph(format!(
                "target `{}`: phony target (no outputs) must not have a cmd",
                t.name
            )));
        }
        if !phony && !has_recipe {
            return Err(Error::Graph(format!(
                "target `{}`: has outputs but no cmd",
                t.name
            )));
        }
        if phony {
            // a phony edge renders only `build <name>: phony <deps>`, so every
            // other field would be dropped without a word
            let dropped = [
                (!t.inputs.is_empty()).then_some("inputs"),
                (!t.implicit_inputs.is_empty()).then_some("implicitInputs"),
                (!t.env.is_empty()).then_some("env"),
                t.depfile.is_some().then_some("depfile"),
                t.restat.then_some("restat"),
                t.pool.is_some().then_some("pool"),
                t.description.is_some().then_some("description"),
            ];
            if let Some(f) = dropped.into_iter().flatten().next() {
                return Err(Error::Graph(format!(
                    "target `{}`: phony target cannot set `{}`",
                    t.name, f
                )));
            }
        }
        if let Some(p) = &t.pool {
            if p != CONSOLE_POOL {
                return Err(Error::Graph(format!(
                    "target `{}`: undefined pool `{}` (duild declares no pools; \
                     only `{}` is built in)",
                    t.name, p, CONSOLE_POOL
                )));
            }
        }
    }
    // a target name that is another target's output would render two edges for
    // the same path, which ninja only rejects at build time
    for t in &v.targets {
        if let Some(owner) = output_owner.get(t.name.as_str()) {
            if *owner != t.name.as_str() {
                return Err(Error::Graph(format!(
                    "target `{}`: name collides with an output of target `{}`",
                    t.name, owner
                )));
            }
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
    // cycle detection via DFS colours; `path` makes the message show the cycle
    fn visit<'a>(
        name: &'a str,
        by_name: &HashMap<&'a str, &'a Target>,
        state: &mut HashMap<&'a str, u8>,
        path: &mut Vec<&'a str>,
    ) -> Result<(), Error> {
        match state.get(name) {
            Some(2) => return Ok(()),
            Some(1) => {
                let from = path.iter().position(|n| *n == name).unwrap_or(0);
                let mut cycle = path[from..].to_vec();
                cycle.push(name);
                return Err(Error::Graph(format!(
                    "dependency cycle: {}",
                    cycle.join(" -> ")
                )));
            }
            _ => {}
        }
        state.insert(name, 1);
        path.push(name);
        for d in &by_name[name].deps {
            visit(&d.name, by_name, state, path)?;
        }
        path.pop();
        state.insert(name, 2);
        Ok(())
    }
    let mut state = HashMap::new();
    for t in &v.targets {
        visit(&t.name, &by_name, &mut state, &mut Vec::new())?;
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

/// A path as ninja's lexer sees it: `$` starts an escape, a space separates
/// words and `:` ends the output list, so each has to be escaped.
fn ninja_path_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '$' => out.push_str("$$"),
            ' ' => out.push_str("$ "),
            ':' => out.push_str("$:"),
            _ => out.push(c),
        }
    }
    out
}

/// A space-separated path list, each path escaped for ninja's lexer
fn ninja_join(paths: &[String]) -> String {
    paths
        .iter()
        .map(|p| ninja_path_escape(p))
        .collect::<Vec<_>>()
        .join(" ")
}

/// ` <paths>` when there are any, nothing when there are none
fn ninja_suffix(paths: &[String]) -> String {
    if paths.is_empty() {
        String::new()
    } else {
        format!(" {}", ninja_join(paths))
    }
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

/// Render one step: `( cd <dir> && <env><argv> )` when it has a dir, else
/// `<env><argv>`. The env stays inside the subshell because `K=V ( cd ... )`,
/// i.e. an assignment before a compound command, is a syntax error. The
/// subshell keeps every step's `dir` relative to build/<id>/: a bare `cd`
/// would be relative to the previous step's cwd, so a target chaining two
/// `stepIn "../.."` steps would climb two levels above the repo.
fn render_step(s: &Step, env_prefix: &str) -> String {
    let argv = format!("{}{}", env_prefix, render_argv(s));
    match &s.dir {
        Some(dir) => format!("( cd {} && {} )", sh_quote(dir), argv),
        None => argv,
    }
}

/// Effective env of a target: rootEnv with the target's own env merged over
/// it (child wins — decision 10).
fn effective_env(v: &Variant, t: &Target) -> Vec<(String, String)> {
    let mut env = v.root_env.clone();
    for (k, val) in &t.env {
        env.retain(|(k2, _)| k2 != k);
        env.push((k.clone(), val.clone()));
    }
    env
}

/// The env as a POSIX assignment list (`K='v 2' K2='x'`), which the shell
/// applies to the command it prefixes with no `env` process in between.
fn env_assignments(env: &[(String, String)]) -> String {
    env.iter()
        .map(|(k, v)| format!("{}={}", k, sh_quote(v)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The target's command line. Convention (decision 21): cmd args in dhall
/// are already relative to build/<id>/ (inputs spelled ../../path, outputs
/// bare). Stop joins with &&, Continue with ;
///
/// Ninja has no per-rule environment and always runs an edge through
/// `/bin/sh -c`, so the env is POSIX prefix assignments (`K=V cmd`) rather than
/// an `env` command: the shell applies them itself at execve, which drops one
/// process per edge (2000 trivial edges, -j8: 2.57 s with `env` vs 1.52 s with
/// assignments, ~40%). One assignment list per edge, never per step, and never
/// in ninja's own environment (that would leak into a hand-run `ninja -f`).
/// A multi-step edge exports the list once instead of prefixing, because an
/// assignment binds to a single simple command — it cannot prefix a subshell
/// and does not carry across `&&`, so the later steps would lose the env.
fn render_cmd(v: &Variant, t: &Target) -> String {
    let sep = if t.on_error_stop { " && " } else { " ; " };
    let env = env_assignments(&effective_env(v, t));
    if t.cmd.len() == 1 {
        let prefix = if env.is_empty() {
            String::new()
        } else {
            format!("{} ", env)
        };
        return render_step(&t.cmd[0], &prefix);
    }
    let chain = t
        .cmd
        .iter()
        .map(|s| render_step(s, ""))
        .collect::<Vec<_>>()
        .join(sep);
    if chain.is_empty() || env.is_empty() {
        chain
    } else {
        format!("export {}; {}", env, chain)
    }
}

/// build/<id>/ -> repo root. Every path in a rendered recipe is relative to
/// the build dir, so this is the only prefix the renderer ever adds.
const UP: &str = "../..";

/// A path as ninja sees it (cwd = build/<id>/): a repo file gets the `../../`
/// prefix, anything outside the repo keeps its absolute spelling. A relative
/// path is repo-root-relative by convention, an absolute one is not.
fn ninja_path(repo_root: &Path, p: &str) -> String {
    let path = Path::new(p);
    let rel = if path.is_absolute() {
        match path.strip_prefix(repo_root) {
            Ok(rel) => rel,
            Err(_) => return p.to_string(),
        }
    } else {
        path
    };
    format!("{}/{}", UP, rel.display())
}

/// The duild binary as a recipe sees it. A duild that lives inside the
/// checkout is spelled relative to build/<id>/ so the manifest stays
/// relocatable; one installed elsewhere keeps its absolute path.
fn duild_command(repo_root: &Path) -> Result<String, Error> {
    let exe = std::env::current_exe().map_err(|e| {
        Error::Io(format!(
            "cannot resolve the running duild binary ({}): the regeneration edge \
             would name a `duild` that may not be on PATH",
            e
        ))
    })?;
    Ok(ninja_path(repo_root, &exe.to_string_lossy()))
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

/// The cmake-style regeneration edge: build.ninja depends on every dhall file
/// the variant imported, so a bare `ninja` re-renders instead of building from
/// a stale graph. `generator = 1` marks it as the manifest's own rule (ninja
/// reloads after running it and keeps it out of `all`/`clean`); `restat = 1`
/// keeps an unchanged manifest from triggering a full rebuild.
fn render_regen_edge(out: &mut String, regen: &Regen) -> Result<(), Error> {
    out.push_str("rule rerender\n");
    out.push_str(&format!(
        "  command = {}\n",
        ninja_escape(&format!(
            "{} --root {} render {}",
            sh_quote(&duild_command(regen.repo_root)?),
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
    out.push_str(&format!(
        "build build.ninja: rerender{}\n\n",
        ninja_suffix(&inputs)
    ));
    Ok(())
}

/// What the build.ninja regeneration edge needs: the variant file, every
/// dhall file it imported, and the repo root (for relative paths).
pub struct Regen<'a> {
    pub variant: &'a str,
    pub inputs: &'a [String],
    pub repo_root: &'a Path,
}

/// Render build.ninja for the variant. Paths inside are relative to
/// build/<id>/ (ninja runs with -C build/<id>); repo-root-relative inputs are
/// rewritten with ../../ and every path is escaped for ninja's lexer.
pub fn render_ninja(v: &Variant, regen: &Regen) -> Result<String, Error> {
    let mut out = String::new();
    out.push_str("# generated by duild — do not edit\n\n");
    render_regen_edge(&mut out, regen)?;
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
        let rule = rules.get(t.name.as_str()).ok_or_else(|| no_rule(t))?;
        out.push_str(&format!("rule {}\n", rule));
        out.push_str(&format!(
            "  command = {}\n",
            ninja_escape(&render_cmd(v, t))
        ));
        if let Some(d) = &t.description {
            out.push_str(&format!("  description = {}\n", ninja_escape(d)));
        }
        if t.interactive {
            // the console pool hands the terminal straight to the child: an
            // interactive guest needs stdin/stdout, not ninja's buffering
            out.push_str(&format!("  pool = {}\n", CONSOLE_POOL));
        }
        out.push('\n');
    }
    for t in &v.targets {
        if t.phony() {
            let deps: Vec<String> = t.deps.iter().map(|d| d.name.clone()).collect();
            out.push_str(&format!(
                "build {}: phony{}\n",
                ninja_path_escape(&t.name),
                ninja_suffix(&deps)
            ));
            continue;
        }
        // a run target's edge is named after the target and never creates the
        // file, so ninja re-runs it every time it is requested
        let outs: Vec<String> = if t.interactive {
            vec![t.name.clone()]
        } else {
            t.outputs.clone()
        };
        let mut deps: Vec<String> = t.deps.iter().map(|d| d.name.clone()).collect();
        deps.extend(t.inputs.iter().map(|i| ninja_path(regen.repo_root, i)));
        let impls: Vec<String> = t
            .implicit_inputs
            .iter()
            .map(|i| ninja_path(regen.repo_root, i))
            .collect();
        let mut edge = format!(
            "build {}: {}",
            ninja_join(&outs),
            rules.get(t.name.as_str()).ok_or_else(|| no_rule(t))?
        );
        edge.push_str(&ninja_suffix(&deps));
        if !impls.is_empty() {
            edge.push_str(&format!(" |{}", ninja_suffix(&impls)));
        }
        out.push_str(&edge);
        out.push('\n');
        if let Some(d) = &t.depfile {
            out.push_str(&format!("  depfile = {}\n", ninja_path_escape(d)));
        }
        if t.restat {
            out.push_str("  restat = 1\n");
        }
        if let Some(p) = &t.pool {
            out.push_str(&format!("  pool = {}\n", ninja_path_escape(p)));
        }
        // name alias so deps can reference the target by name (when the name
        // is not itself one of the outputs)
        if !outs.iter().any(|o| o == &t.name) {
            out.push_str(&format!(
                "build {}: phony{}\n",
                ninja_path_escape(&t.name),
                ninja_suffix(&outs)
            ));
        }
    }
    if !v.default.is_empty() {
        out.push_str(&format!("\ndefault{}\n", ninja_suffix(&v.default)));
    }
    Ok(out)
}

/// `render_ninja` on a graph `validate` has not seen: say which target, not
/// `expect`.
fn no_rule(t: &Target) -> Error {
    Error::Graph(format!(
        "target `{}`: every recipe target needs a rule (duplicate name?)",
        t.name
    ))
}

/// The compile_commands.json entry for a target: `directory` is the recipe's
/// own working directory (build/<id>/, or build/<id>/<step dir>) and `command`
/// is its argv, already spelled relative to that directory.
fn compile_entry(t: &Target, repo_root: &Path, variant_id: &str) -> Result<(PathBuf, Step), Error> {
    let step = t
        .cmd
        .first()
        .ok_or_else(|| Error::Graph(format!("target `{}`: compileFile without a cmd", t.name)))?;
    let build = repo_root.join(BUILD_DIR).join(variant_id);
    let dir = match &step.dir {
        Some(d) if Path::new(d).is_absolute() => PathBuf::from(d),
        Some(d) => build.join(d),
        None => build,
    };
    Ok((dir, step.clone()))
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
        let output = t.outputs.first().ok_or_else(|| {
            Error::Graph(format!(
                "target `{}`: compileFile without an output",
                t.name
            ))
        })?;
        let (dir, step) = compile_entry(t, repo_root, &v.id)?;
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
            "output": output,
        }));
    }
    serde_json::to_string_pretty(&entries).map_err(|e| Error::Io(format!("{}", e)))
}

/// Write `content` to `path` only when it differs (keeps ninja from
/// re-triggering on mtime bumps)
pub fn write_if_changed(path: &Path, content: &str) -> Result<(), Error> {
    match std::fs::read_to_string(path) {
        Ok(old) if old == content => return Ok(()),
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        // an unreadable manifest is not "empty": overwriting it would hide a
        // permission/link problem until ninja ran
        Err(e) => return Err(Error::Io(format!("{}: {}", path.display(), e))),
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Error::Io(format!("{}", e)))?;
    }
    std::fs::write(path, content).map_err(|e| Error::Io(format!("{}: {}", path.display(), e)))
}

/// Render a variant into build/<id>/: build.ninja + compile_commands.json.
/// Both are computed before either is written, so a failure leaves the
/// previous pair in place instead of a fresh manifest next to a stale compdb.
pub fn render(variant_path: &str, repo_root: &Path) -> Result<Variant, Error> {
    let (v, mut inputs, config) = load_variant_full(variant_path)?;
    // the variant file itself is the root source, not one of its imports
    inputs.insert(0, variant_path.to_string());
    let dir = build_dir(repo_root, &v);
    let ninja = render_ninja(
        &v,
        &Regen {
            variant: variant_path,
            inputs: &inputs,
            repo_root,
        },
    )?;
    let cc = render_compile_commands(&v, repo_root)?;
    write_if_changed(&dir.join("build.ninja"), &ninja)?;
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
    repo_root.join(BUILD_DIR).join(&v.id)
}

/// Point the root compile_commands.json at a variant's file: a relative
/// symlink, so clangd finds it from the repo root and it never goes stale
/// (duild rewrites build/<id>/compile_commands.json on every render).
pub fn compdb(variant_path: &str, repo_root: &Path) -> Result<String, Error> {
    let v = render(variant_path, repo_root)?;
    let target = PathBuf::from(BUILD_DIR)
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
        assert_eq!(
            validate(&v).unwrap_err().to_string(),
            "build graph error: dependency cycle: all -> obj -> all"
        );
    }

    /// Every rejection `validate` owns, one variant each.
    type Case = (&'static str, Box<dyn Fn(&mut Variant)>);

    #[test]
    fn validate_rejects_broken_graphs() {
        let cases: Vec<Case> = vec![
            (
                "single path segment",
                Box::new(|v| v.id = "../x".to_string()),
            ),
            (
                "single path segment",
                Box::new(|v| v.id = "a/b".to_string()),
            ),
            (
                "duplicate output",
                Box::new(|v| v.targets[2].outputs = vec!["app".to_string()]),
            ),
            (
                "name collides with an output",
                Box::new(|v| v.targets[0].name = "main.o".to_string()),
            ),
            (
                "has outputs but no cmd",
                Box::new(|v| v.targets[2].cmd.clear()),
            ),
            (
                "must not have a cmd",
                Box::new(|v| v.targets[0].cmd = v.targets[2].cmd.clone()),
            ),
            (
                "phony target cannot set `inputs`",
                Box::new(|v| v.targets[0].inputs = vec!["main.cc".to_string()]),
            ),
            (
                "phony target cannot set `restat`",
                Box::new(|v| v.targets[0].restat = true),
            ),
            (
                "undefined pool",
                Box::new(|v| v.targets[2].pool = Some("link".to_string())),
            ),
            (
                "compileFile but no cmd",
                Box::new(|v| {
                    v.targets[1].cmd.clear();
                    v.targets[1].outputs.clear();
                }),
            ),
            (
                "default target `nope` not found",
                Box::new(|v| v.default = vec!["nope".to_string()]),
            ),
            (
                "is absolute; every manifest path is relative",
                Box::new(|v| v.targets[2].outputs = vec!["/tmp/app.o".to_string()]),
            ),
            (
                "env name `BAD KEY` is not a plain identifier",
                Box::new(|v| v.targets[1].env = vec![("BAD KEY".to_string(), "1".to_string())]),
            ),
            (
                "variant rootEnv: env name `A=B`",
                Box::new(|v| v.root_env = vec![("A=B".to_string(), "1".to_string())]),
            ),
            (
                "phony target cannot set `env`",
                Box::new(|v| v.targets[0].env = vec![("WHO".to_string(), "x".to_string())]),
            ),
            (
                "phony target cannot set `description`",
                Box::new(|v| v.targets[0].description = Some("x".to_string())),
            ),
            (
                "depfile `/tmp/main.o.d` is absolute",
                Box::new(|v| v.targets[2].depfile = Some("/tmp/main.o.d".to_string())),
            ),
            (
                "a target name is empty",
                Box::new(|v| v.targets[0].name = String::new()),
            ),
            (
                "an output is the empty string",
                Box::new(|v| v.targets[2].outputs = vec![String::new()]),
            ),
        ];
        for (want, break_it) in cases {
            let mut v = fixture_variant();
            break_it(&mut v);
            let err = validate(&v).expect_err(want).to_string();
            assert!(err.contains(want), "{} does not mention `{}`", err, want);
        }
        // the console pool is the one ninja defines itself
        let mut v = fixture_variant();
        v.targets[2].pool = Some(CONSOLE_POOL.to_string());
        assert!(validate(&v).is_ok());
    }

    #[test]
    fn field_errors_name_their_record() {
        let text = |s: &str| {
            Rc::new(Expr::Text {
                value: s.into(),
                sloc: dhallrs::SLoc::unknown(),
            })
        };
        let node = Expr::Record {
            fields: vec![
                ("name".into(), text("obj/foo.o")),
                ("rspfile".into(), text("x")),
            ],
            sloc: dhallrs::SLoc::unknown(),
        };
        let err = field(&node, "implicitInputs", "target `obj/foo.o`")
            .unwrap_err()
            .to_string();
        assert!(err.contains("target `obj/foo.o`: missing field `implicitInputs`"));
        let err = expect_fields(&node, TARGET_FIELDS, "target `obj/foo.o`")
            .unwrap_err()
            .to_string();
        assert!(err.contains("target `obj/foo.o`: unknown field `rspfile`"));
    }

    /// A field that is present but has the wrong type names the record and the
    /// field, so a config typo points at the line to fix.
    #[test]
    fn wrongly_typed_fields_name_the_field() {
        let text = |s: &str| {
            Rc::new(Expr::Text {
                value: s.into(),
                sloc: dhallrs::SLoc::unknown(),
            })
        };
        let node = Expr::Record {
            fields: vec![
                ("name".into(), text("app")),
                ("restat".into(), text("yes")),
                ("env".into(), text("not-a-map")),
            ],
            sloc: dhallrs::SLoc::unknown(),
        };
        let ctx = "target `app`";
        let err = bool_field(&node, "restat", ctx).unwrap_err().to_string();
        assert!(
            err.contains("target `app`: field `restat`: expected Bool, got"),
            "{}",
            err
        );
        let err = env_field(&node, "env", ctx).unwrap_err().to_string();
        assert!(
            err.contains("target `app`: field `env`: expected Map Text Text (env)"),
            "{}",
            err
        );
    }

    /// An `Env` value that is not Text used to be `format!`ed into the env,
    /// which handed the shell a `K=V` it never should have seen.
    #[test]
    fn non_text_env_value_is_an_error() {
        let key = dhallrs::map::MapKey::Text("WHO".into());
        let value = Rc::new(Expr::Natural {
            value: 1,
            sloc: dhallrs::SLoc::unknown(),
        });
        let node = Expr::Map {
            map: Rc::new(dhallrs::map::PMap::new().insert(key, value)),
            sloc: dhallrs::SLoc::unknown(),
        };
        let err = as_env(&node, "target `app`: field `env`")
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("target `app`: field `env`: env `WHO`: expected Text, got 1"),
            "{}",
            err
        );
    }

    #[test]
    fn ninja_path_escape_covers_the_lexer() {
        assert_eq!(ninja_path_escape("plain/path.o"), "plain/path.o");
        assert_eq!(ninja_path_escape("My Projects/a.o"), "My$ Projects/a.o");
        assert_eq!(ninja_path_escape("a:b.o"), "a$:b.o");
        assert_eq!(ninja_path_escape("$x"), "$$x");
        assert_eq!(
            ninja_join(&["My Dir/a:b".to_string(), "c".to_string()]),
            "My$ Dir/a$:b c"
        );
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
        )
        .unwrap();
        // rootEnv ROOT=1 merged under the target's own env (child wins), as a
        // prefix assignment rather than an `env` process
        assert!(n.contains(
            "rule r_app\n  command = ROOT='1' CXX='clang++' 'clang++' '-o' 'app' '../../main.cc'"
        ));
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
            render_step(&s, ""),
            "( cd '/repo/kernel' && 'clang' '-c' 'a.cc' )"
        );
        let s = Step { dir: None, ..s };
        assert_eq!(render_step(&s, ""), "'clang' '-c' 'a.cc'");
    }

    /// The env is one POSIX assignment prefix on a single-step edge and one
    /// `export` head on a chain: never an `env` process, never per step.
    #[test]
    fn env_is_one_assignment_list_per_edge() {
        let mut v = fixture_variant();
        v.root_env = vec![("ROOT".to_string(), "two words".to_string())];
        let t = v.targets[1].clone();
        assert_eq!(
            render_cmd(&v, &t),
            "ROOT='two words' CXX='clang++' 'clang++' '-o' 'app' '../../main.cc'"
        );
        // a chain exports once instead of repeating the list per step
        let mut chained = t.clone();
        chained.cmd = vec![t.cmd[0].clone(), t.cmd[0].clone()];
        assert_eq!(
            render_cmd(&v, &chained),
            "export ROOT='two words' CXX='clang++'; 'clang++' '-o' 'app' '../../main.cc' && \
             'clang++' '-o' 'app' '../../main.cc'"
        );
        // a step with a dir keeps the assignments with the command inside the
        // subshell: `K=V ( cd ... )` is not valid shell
        let mut dir_step = t.clone();
        dir_step.cmd = vec![Step {
            dir: Some("../..".to_string()),
            ..t.cmd[0].clone()
        }];
        assert_eq!(
            render_cmd(&v, &dir_step),
            "( cd '../..' && ROOT='two words' CXX='clang++' 'clang++' '-o' 'app' '../../main.cc' )"
        );
        // no env at all -> a bare command line
        let mut bare = fixture_variant();
        bare.root_env.clear();
        bare.targets[1].env.clear();
        assert_eq!(
            render_cmd(&bare, &bare.targets[1]),
            "'clang++' '-o' 'app' '../../main.cc'"
        );
    }

    /// A step dir is relative to build/<id>/, not to the previous step's cwd:
    /// chaining two `stepIn "../.."` steps must not climb out of the repo.
    #[test]
    fn chained_step_dirs_do_not_accumulate() {
        let mut v = fixture_variant();
        v.root_env.clear();
        let mut t = v.targets[1].clone();
        t.env.clear();
        let step = Step {
            exe: "sh".to_string(),
            args: vec!["-c".to_string(), "true".to_string()],
            dir: Some("../..".to_string()),
        };
        t.cmd = vec![step.clone(), step];
        v.targets[1] = t;
        let cmd = render_cmd(&v, &v.targets[1]);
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
        // a relative path is repo-root-relative by convention
        assert_eq!(ninja_path(root, "kernel/a.cc"), "../../kernel/a.cc");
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
