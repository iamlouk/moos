//! duild (dhall build) library: load a variant dhall file, validate the build
//! graph, render `build/<variant-id>/build.ninja` (+ per-variant
//! compile_commands.json). Ninja executes; duild only renders.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use dhallrs::ast::{Expr, Node};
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
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Target {
    pub name: String,
    pub deps: Vec<String>,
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
}

impl Target {
    pub fn phony(&self) -> bool {
        self.outputs.is_empty()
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
    if timing {
        eprintln!("total: {:?}", t0.elapsed());
    }
    Ok(v)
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
    let term = Node::app(gen_node, arg_node, dhallrs::SLoc::unknown());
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

fn field<'n>(node: &'n Node, name: &str) -> Result<&'n Node, Error> {
    let node = strip_annot(node);
    match &node.expr {
        Expr::Record(fields) => fields
            .iter()
            .find(|(k, _)| &**k == name)
            .map(|(_, v)| v.as_ref())
            .ok_or_else(|| Error::Graph(format!("missing field `{}`", name))),
        _ => Err(Error::Graph(format!("expected record, got {}", node))),
    }
}

/// Strip a type annotation (`e : T` normalizes to Annot around the value)
fn strip_annot<'n>(node: &'n Node) -> &'n Node {
    match &node.expr {
        Expr::Annot { expr, .. } => strip_annot(expr),
        _ => node,
    }
}

fn as_text(node: &Node) -> Result<String, Error> {
    let node = strip_annot(node);
    match &node.expr {
        Expr::Text(s) => Ok(s.to_string()),
        _ => Err(Error::Graph(format!("expected Text, got {}", node))),
    }
}

fn as_bool(node: &Node) -> Result<bool, Error> {
    let node = strip_annot(node);
    match &node.expr {
        Expr::Bool(b) => Ok(*b),
        _ => Err(Error::Graph(format!("expected Bool, got {}", node))),
    }
}

fn as_list_text(node: &Node) -> Result<Vec<String>, Error> {
    let node = strip_annot(node);
    match &node.expr {
        Expr::ListLiteral(elems) => elems.iter().map(|e| as_text(e)).collect(),
        Expr::EmptyList(_) => Ok(Vec::new()),
        _ => Err(Error::Graph(format!("expected List Text, got {}", node))),
    }
}

fn as_list_node(node: &Node) -> Result<Vec<Rc<Node>>, Error> {
    let node = strip_annot(node);
    match &node.expr {
        Expr::ListLiteral(elems) => Ok(elems.iter().map(|e| Rc::new((**e).clone())).collect()),
        Expr::EmptyList(_) => Ok(Vec::new()),
        _ => Err(Error::Graph(format!("expected list, got {}", node))),
    }
}

fn as_env(node: &Node) -> Result<Vec<(String, String)>, Error> {
    let node = strip_annot(node);
    match &node.expr {
        Expr::Map(m) => Ok(m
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

fn as_optional_text(node: &Node) -> Result<Option<String>, Error> {
    let node = strip_annot(node);
    match &node.expr {
        Expr::OptionalNone(_) => Ok(None),
        Expr::OptionalSome(v) => Ok(Some(as_text(v)?)),
        _ => Err(Error::Graph(format!(
            "expected Optional Text, got {}",
            node
        ))),
    }
}

fn as_on_error(node: &Node) -> Result<bool, Error> {
    let node = strip_annot(node);
    match &node.expr {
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

fn as_step(node: &Node) -> Result<Step, Error> {
    Ok(Step {
        exe: as_text(field(node, "exe")?)?,
        args: as_list_text(field(node, "args")?)?,
    })
}

fn as_target(node: &Node) -> Result<Target, Error> {
    Ok(Target {
        name: as_text(field(node, "name")?)?,
        deps: as_list_text(field(node, "deps")?)?,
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
    })
}

fn extract_variant(node: &Node) -> Result<Variant, Error> {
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
    use std::collections::HashSet;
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
    }
    for t in &v.targets {
        for d in &t.deps {
            if !names.contains(d) {
                return Err(Error::Graph(format!(
                    "target `{}`: dangling dep `{}`",
                    t.name, d
                )));
            }
        }
    }
    // cycle detection via DFS colors
    fn visit<'a>(
        name: &'a str,
        targets: &'a [Target],
        state: &mut std::collections::HashMap<&'a str, u8>,
    ) -> Result<(), Error> {
        match state.get(name) {
            Some(2) => return Ok(()),
            Some(1) => return Err(Error::Graph(format!("dependency cycle at `{}`", name))),
            _ => {}
        }
        state.insert(name, 1);
        let t = targets.iter().find(|t| t.name == name).unwrap();
        for d in &t.deps {
            visit(d, targets, state)?;
        }
        state.insert(name, 2);
        Ok(())
    }
    let mut state = std::collections::HashMap::new();
    for t in &v.targets {
        visit(&t.name, &v.targets, &mut state)?;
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

/// Render one step as a shell command word sequence
fn render_step(s: &Step) -> String {
    let mut out = sh_quote(&s.exe);
    for a in &s.args {
        out.push(' ');
        out.push_str(&sh_quote(a));
    }
    out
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
    let steps: Vec<String> = t.cmd.iter().map(render_step).collect();
    let sep = if t.on_error_stop { " && " } else { " ; " };
    let mut cmd = steps.join(sep);
    let env = if with_env {
        effective_env(v, t)
    } else {
        Vec::new()
    };
    if !env.is_empty() {
        let mut prefix = String::from("env");
        for (k, val) in &env {
            prefix.push(' ');
            prefix.push_str(&format!("{}={}", k, sh_quote(val)));
        }
        prefix.push(' ');
        cmd = format!("{}{}", prefix, cmd);
    }
    cmd
}

fn render_cmd(v: &Variant, t: &Target) -> String {
    render_cmd_env(v, t, true)
}

/// A repo-root-relative input as a path from build/<id>/; absolute inputs
/// (host tools such as the duild binary) are already unambiguous.
fn repo_path(up: &str, input: &str) -> String {
    if Path::new(input).is_absolute() {
        input.to_string()
    } else {
        format!("{}{}", up, input)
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
pub fn render_ninja(v: &Variant) -> String {
    let mut out = String::new();
    out.push_str("# generated by duild — do not edit\n\n");
    let up = "../../"; // build/<id>/ -> repo root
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
        out.push_str(&format!("  command = {}\n", render_cmd(v, t)));
        if let Some(d) = &t.description {
            out.push_str(&format!("  description = {}\n", d));
        }
        out.push('\n');
    }
    for t in &v.targets {
        if t.phony() {
            out.push_str(&format!("build {}: phony {}\n", t.name, t.deps.join(" ")));
            continue;
        }
        let outs: Vec<String> = t.outputs.iter().map(|o| o.clone()).collect();
        let mut deps: Vec<String> = t.deps.clone();
        deps.extend(t.inputs.iter().map(|i| repo_path(up, i)));
        let impls: Vec<String> = t.implicit_inputs.iter().map(|i| repo_path(up, i)).collect();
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

/// If the target's cmd is a single `/bin/sh -c <recipe>` step, return the
/// recipe; if the recipe starts with `cd <dir> && `, split off the dir
/// (resolved against build/<id>/ to a repo-root-relative path) and the rest.
fn unwrap_sh_c(t: &Target, variant_id: &str) -> Option<(Option<String>, String)> {
    if t.cmd.len() != 1
        || t.cmd[0].exe != "/bin/sh"
        || t.cmd[0].args.len() != 2
        || t.cmd[0].args[0] != "-c"
    {
        return None;
    }
    let inner = t.cmd[0].args[1].clone();
    if let Some(rest) = inner.strip_prefix("cd ") {
        if let Some((dir, rest)) = rest.split_once(" && ") {
            let mut segs: Vec<&str> = vec!["build", variant_id];
            for s in dir.split('/') {
                match s {
                    "." | "" => {}
                    ".." => {
                        if segs.len() > 1 {
                            segs.pop();
                        }
                    }
                    other => segs.push(other),
                }
            }
            let rel = if segs[0] == "build" {
                segs[1..].join("/")
            } else {
                segs.join("/")
            };
            return Some((Some(rel), rest.to_string()));
        }
    }
    Some((None, inner))
}

/// Per-variant compile_commands.json entries (targets with compileFile set).
/// Plain argv commands are rendered repo-root-relative (clang-tidy runs from
/// the root); single-step `sh -c 'cd <dir> && ...'` recipes (used to keep
/// byte-identical DWARF paths) are unwrapped so `directory` is the recipe's
/// own working directory and `command` is the recipe body.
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
        if let Some((cwd, inner)) = unwrap_sh_c(t, &v.id) {
            let dir = match &cwd {
                Some(d) => repo_root.join(d),
                None => repo_root.to_path_buf(),
            };
            entries.push(serde_json::json!({
                "directory": dir.to_string_lossy(),
                "command": inner,
                "file": file,
                "output": format!("build/{}/{}", v.id, t.outputs[0]),
            }));
            continue;
        }
        // repo-root-relative: strip the ../../ prefix from input args, prefix
        // bare outputs with build/<id>/, and drop the env prefix (consumers
        // like tidy-run.py split `command` on whitespace and expect argv0)
        let mut cmd = render_cmd_env(v, t, false);
        cmd = cmd.replace("'../../", "'");
        for o in &t.outputs {
            let needle = sh_quote(o);
            let repl = sh_quote(&format!("build/{}/{}", v.id, o));
            cmd = cmd.replace(&needle, &repl);
        }
        entries.push(serde_json::json!({
            "directory": repo_root.to_string_lossy(),
            "command": cmd,
            "file": file,
            "output": format!("build/{}/{}", v.id, t.outputs[0]),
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
    let v = load_variant(variant_path)?;
    let dir = repo_root.join("build").join(&v.id);
    write_if_changed(&dir.join("build.ninja"), &render_ninja(&v))?;
    let cc = render_compile_commands(&v, repo_root)?;
    write_if_changed(&dir.join("compile_commands.json"), &format!("{}\n", cc))?;
    Ok(v)
}

pub fn build_dir(repo_root: &Path, v: &Variant) -> PathBuf {
    repo_root.join("build").join(&v.id)
}

/// Concatenate the per-variant compile_commands.json entries into the root
/// compile_commands.json (clangd reads it from the repo root). One entry per
/// file: the first variant listed wins for shared sources.
pub fn compdb(variant_paths: &[String], repo_root: &Path) -> Result<String, Error> {
    let mut entries: Vec<serde_json::Value> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for path in variant_paths {
        let v = render(path, repo_root)?;
        let file = build_dir(repo_root, &v).join("compile_commands.json");
        let text = std::fs::read_to_string(&file)
            .map_err(|e| Error::Io(format!("{}: {}", file.display(), e)))?;
        let parsed: Vec<serde_json::Value> = serde_json::from_str(&text)
            .map_err(|e| Error::Io(format!("{}: {}", file.display(), e)))?;
        for e in parsed {
            let key = e
                .get("file")
                .and_then(|f| f.as_str())
                .unwrap_or_default()
                .to_string();
            if seen.insert(key) {
                entries.push(e);
            }
        }
    }
    let out = serde_json::to_string_pretty(&entries).map_err(|e| Error::Io(format!("{}", e)))?;
    write_if_changed(
        &repo_root.join("compile_commands.json"),
        &format!("{}\n", out),
    )?;
    Ok(format!(
        "wrote compile_commands.json ({} entries)",
        entries.len()
    ))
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
                    deps: vec!["app".to_string()],
                    ..Default::default()
                },
                Target {
                    name: "app".to_string(),
                    deps: vec!["obj".to_string()],
                    inputs: vec!["main.cc".to_string()],
                    outputs: vec!["app".to_string()],
                    cmd: vec![Step {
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
        v.targets[0].deps = vec!["nope".to_string()];
        assert!(validate(&v)
            .unwrap_err()
            .to_string()
            .contains("dangling dep"));
        let mut v = fixture_variant();
        v.targets[0].deps = vec!["obj".to_string()];
        v.targets[2].deps = vec!["all".to_string()];
        assert!(validate(&v).unwrap_err().to_string().contains("cycle"));
    }

    #[test]
    fn render_ninja_shape() {
        let v = fixture_variant();
        let n = render_ninja(&v);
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
    fn compile_commands_unwraps_sh_c() {
        let mut v = fixture_variant();
        let mut t = v.targets[1].clone(); // app: make it a sh -c recipe
        t.cmd = vec![Step {
            exe: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                "cd ../../kernel && /opt/llvm/bin/clang -c main.cc -o /repo/build/test-release/app"
                    .to_string(),
            ],
        }];
        v.targets[1] = t;
        let root = Path::new("/repo");
        let cc = render_compile_commands(&v, root).unwrap();
        assert!(cc.contains("\"directory\": \"/repo/kernel\""));
        assert!(cc.contains(
            "\"command\": \"/opt/llvm/bin/clang -c main.cc -o /repo/build/test-release/app\""
        ));
        assert!(cc.contains("\"file\": \"main.cc\""));
    }

    #[test]
    fn render_compile_commands_shape() {
        let v = fixture_variant();
        let root = Path::new("/repo");
        let cc = render_compile_commands(&v, root).unwrap();
        assert!(cc.contains("\"directory\": \"/repo\""));
        assert!(cc.contains("\"file\": \"main.cc\""));
        assert!(cc.contains("build/test-release/app"));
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
