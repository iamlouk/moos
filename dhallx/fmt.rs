//! `dhall --format`: parse, then pretty-print in a canonical multi-line
//! layout, keeping the source's comments where they were written.
//!
//! The AST does not carry comments, so the lexer captures them as trivia
//! (`lex::Comment`) and the printer re-emits each one on its own line. Both
//! comments and nodes are anchored by source position ([`Pos`]): the printer
//! walks the tree in source order and, before printing a node (or the next
//! item of a broken record / list / union / `let` chain), emits every pending
//! comment that starts before it. A subtree that encloses a comment is never
//! printed through the one-line `Display` — it breaks instead — so a comment
//! cannot be carried past the text it preceded. Comments keep their relative
//! order and none is dropped or duplicated. A comment written after the last
//! token of a construct has no following node to anchor to, so it is emitted
//! right after that construct.
//!
//! Layout rules: a construct that fits in 80 columns prints on one line
//! (via the precedence-aware `Display`); otherwise `let` chains, records,
//! lists, unions, `if`, lambdas, applications and binary operators break
//! onto multiple lines. The output always re-parses to the same AST and is
//! idempotent (`format(format(x)) == format(x)`).
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use crate::ast::{to_prec_string, Expr, Prec, VarDef};
use crate::lex::Comment;
use crate::SLoc;

/// Line width the layout targets
const WIDTH: usize = 80;

/// Parse `source` (reporting errors against `label`) and pretty-print it,
/// re-emitting the source's comments.
pub fn format_source(
    label: &str,
    source: &str,
    ctx: &crate::Context,
) -> Result<String, crate::Error> {
    let (expr, comments) = crate::ast::Parser::parse_with_label_ctx_trivia(label, source, ctx)?;
    Ok(format_node(&expr, &comments))
}

/// Pretty-print an already-parsed expression with the given comment trivia.
pub fn format_node(expr: &Expr, comments: &[Comment]) -> String {
    let mut p = Printer {
        out: String::new(),
        col: 0,
        line_used: false,
        comments,
        ci: 0,
    };
    p.node(expr, Prec::Lowest, 0);
    // The rest are written after the last node of the file
    p.flush(Pos::MAX, 0);
    while p.out.ends_with(['\n', ' ']) {
        p.out.pop();
    }
    p.out.push('\n');
    p.out
}

/// Position of a node or a comment in its source, ordered as in the source
/// (line, then column). Comments are attached by this: a node with no position
/// (line 0) is not anchored, so comments around it fall through to the next
/// anchored node.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Pos {
    line: u32,
    col: u32,
}

impl Pos {
    /// Sorts after every real position
    const MAX: Self = Self {
        line: u32::MAX,
        col: u32::MAX,
    };

    fn of(sloc: &SLoc) -> Self {
        Self {
            line: sloc.line,
            col: sloc.col,
        }
    }

    fn of_comment(c: &Comment) -> Self {
        Self {
            line: c.line as u32,
            col: c.col as u32,
        }
    }
}

/// Position of the last node of `e`'s subtree. The tree is walked in source
/// order, so a comment before this position is inside `e` and one at or after
/// it follows `e`'s content.
fn span_max(e: &Expr) -> Pos {
    let mut max = Pos::of(&e.sloc());
    let _ = crate::eval::map_children(e, &mut |c| {
        max = max.max(span_max(c));
        Rc::clone(c)
    });
    max
}

/// `e` on one line, parenthesized when `parent` binds tighter. `Display`
/// prints a lambda without the parens its binder needs (`\\x : T -> b`, which
/// the reference rejects), so lambda bodies are rendered here instead.
fn one_line(e: &Expr, parent: Prec) -> String {
    let Expr::Lambda { binder, body, .. } = e else {
        return to_prec_string(e, parent);
    };
    let mut s = String::from("λ(");
    s.push_str(&binder.name);
    if let Some(t) = &binder.declared_type {
        s.push_str(" : ");
        s.push_str(&to_prec_string(t, Prec::Lowest));
    }
    s.push_str(") -> ");
    s.push_str(&one_line(body, Prec::Lowest));
    if e.needs_parens(parent) {
        s.insert(0, '(');
        s.push(')');
    }
    s
}

struct Printer<'a> {
    out: String,
    /// column of the next character (chars, not bytes)
    col: usize,
    /// the current line has content beyond its indentation
    line_used: bool,
    /// comments in source order
    comments: &'a [Comment],
    /// next unemitted comment
    ci: usize,
}

impl Printer<'_> {
    fn text(&mut self, s: &str) {
        for c in s.chars() {
            if c == '\n' {
                self.col = 0;
            } else {
                self.col += 1;
            }
        }
        if !s.is_empty() {
            self.line_used = !s.ends_with('\n');
        }
        self.out.push_str(s);
    }

    /// Break to a fresh line indented by `indent`; a no-op when the cursor is
    /// already at the start of such a line, so callers need not track it.
    fn nl(&mut self, indent: usize) {
        if !self.line_used && self.col == indent {
            return;
        }
        while self.out.ends_with(' ') {
            self.out.pop();
        }
        self.out.push('\n');
        for _ in 0..indent {
            self.out.push(' ');
        }
        self.col = indent;
        self.line_used = false;
    }

    /// Does the one-line rendering `s` fit on the current line?
    fn fits(&self, s: &str) -> bool {
        !s.contains('\n') && self.col + s.chars().count() <= WIDTH
    }

    /// Are there comments the printer has not emitted yet?
    fn pending(&self) -> bool {
        self.ci < self.comments.len()
    }

    /// Does `e`'s subtree start after the next pending comment?
    fn encloses_comment(&self, e: &Expr) -> bool {
        self.pending() && Pos::of_comment(&self.comments[self.ci]) < span_max(e)
    }

    /// Emit every pending comment starting before `upto`, each on its own line
    /// at `indent`.
    fn flush(&mut self, upto: Pos, indent: usize) {
        while self.pending() && Pos::of_comment(&self.comments[self.ci]) < upto {
            self.emit(indent);
        }
    }

    fn emit(&mut self, indent: usize) {
        let text = self.comments[self.ci].text.clone();
        self.ci += 1;
        self.nl(indent);
        self.text(&text);
        self.nl(indent);
    }

    /// A space, unless a comment just ended the line (the item then starts at
    /// the current indentation).
    fn gap(&mut self) {
        if self.line_used {
            self.text(" ");
        }
    }

    /// Write `sep` + the child on this line when it fits and holds no comment,
    /// else break: newline at `indent` and print the child multi-line. Never
    /// leaves a trailing separator before the newline.
    fn sep_child(&mut self, sep: &str, child: &Expr, prec: Prec, indent: usize) {
        let one = one_line(child, prec);
        if !self.encloses_comment(child) && self.fits(&one) {
            self.text(sep);
            self.text(&one);
        } else {
            self.text(sep.trim_end());
            self.nl(indent);
            self.node(child, prec, indent);
        }
    }

    /// Print `e`; `parent` is the precedence of the surrounding context,
    /// `indent` the column at which continuation lines align. Parens required
    /// by `parent` wrap the whole (possibly multi-line) rendering.
    fn node(&mut self, e: &Expr, parent: Prec, indent: usize) {
        self.flush(Pos::of(&e.sloc()), indent);
        if e.needs_parens(parent) {
            self.text("(");
            self.dispatch(e, Prec::Lowest, indent);
            self.text(")");
        } else {
            self.dispatch(e, parent, indent);
        }
    }

    fn dispatch(&mut self, e: &Expr, parent: Prec, indent: usize) {
        match e {
            Expr::Let { .. } => self.let_chain(e, indent),
            Expr::Record { .. } | Expr::RecordType { .. } => self.record(e, parent, indent),
            Expr::ListLiteral { .. } => self.list(e, parent, indent),
            Expr::UnionType { .. } => self.union(e, parent, indent),
            Expr::If { .. } => self.if_expr(e, parent, indent),
            Expr::Lambda { .. } | Expr::Forall { .. } => self.arrow(e, parent, indent),
            Expr::App { .. } => self.app_spine(e, parent, indent),
            Expr::Annot { .. } => self.annot(e, parent, indent),
            Expr::OptionalSome { value, .. } => {
                self.line_or(e, parent, |p| {
                    p.text("Some");
                    p.sep_child(" ", value, Prec::Completion, indent + 2);
                });
            }
            Expr::OptionalNone { elem_type, .. } => {
                self.line_or(e, parent, |p| {
                    p.text("None");
                    p.sep_child(" ", elem_type, Prec::Completion, indent + 2);
                });
            }
            _ => self.binary_or_line(e, parent, indent),
        }
    }

    /// One-line rendering (with precedence parens) when it fits and holds no
    /// comment, else fall through to `broken` for a multi-line layout.
    fn line_or(&mut self, e: &Expr, parent: Prec, broken: impl FnOnce(&mut Self)) {
        let one = one_line(e, parent);
        if !self.encloses_comment(e) && self.fits(&one) {
            self.text(&one);
        } else {
            broken(self);
        }
    }

    fn let_chain(&mut self, e: &Expr, indent: usize) {
        // Flatten `let a = … in let b = … in body` into a chain
        let mut lets: Vec<(&VarDef, &Rc<Expr>)> = Vec::new();
        let mut body = e;
        while let Expr::Let {
            binder,
            value,
            body: next,
            ..
        } = body
        {
            lets.push((binder, value));
            body = next;
        }
        self.line_or(e, Prec::Lowest, |p| {
            for (binder, value) in &lets {
                p.flush(Pos::of(&binder.sloc), indent);
                p.text("let ");
                p.binder(binder);
                p.sep_child(" = ", value, Prec::Lowest, indent + 6);
                p.nl(indent);
            }
            p.flush(Pos::of(&body.sloc()), indent);
            p.text("in ");
            p.node(body, Prec::Lowest, indent + 3);
        });
    }

    fn binder(&mut self, binder: &VarDef) {
        self.text(&binder.name);
        if let Some(t) = &binder.declared_type {
            self.text(" : ");
            self.text(&one_line(t, Prec::Lowest));
        }
    }

    fn record(&mut self, e: &Expr, parent: Prec, indent: usize) {
        let fields: &[(Rc<str>, Rc<Expr>)] = match e {
            Expr::Record { fields, .. } | Expr::RecordType { fields, .. } => fields,
            _ => unreachable!(),
        };
        self.line_or(e, parent, |p| {
            let is_type = matches!(e, Expr::RecordType { .. });
            let sep = if is_type { " : " } else { " = " };
            p.text("{");
            for (i, (k, v)) in fields.iter().enumerate() {
                p.flush(Pos::of(&v.sloc()), indent);
                if i == 0 {
                    p.gap();
                } else {
                    p.nl(indent);
                    p.text(", ");
                }
                p.text(k);
                p.sep_child(sep, v, Prec::Lowest, indent + 2);
            }
            p.nl(indent);
            p.text("}");
        });
    }

    fn list(&mut self, e: &Expr, parent: Prec, indent: usize) {
        let Expr::ListLiteral { elems, .. } = e else {
            unreachable!()
        };
        self.line_or(e, parent, |p| {
            p.text("[");
            for (i, elem) in elems.iter().enumerate() {
                p.flush(Pos::of(&elem.sloc()), indent);
                if i == 0 {
                    p.gap();
                } else {
                    p.nl(indent);
                    p.text(", ");
                }
                p.node(elem, Prec::Lowest, indent + 2);
            }
            p.nl(indent);
            p.text("]");
        });
    }

    fn union(&mut self, e: &Expr, parent: Prec, indent: usize) {
        let Expr::UnionType { alts, .. } = e else {
            unreachable!()
        };
        self.line_or(e, parent, |p| {
            p.text("<");
            for (i, (k, v)) in alts.iter().enumerate() {
                // An alternative without a type carries no position, so a
                // comment written above it attaches to the next node instead.
                if let Some(t) = v {
                    p.flush(Pos::of(&t.sloc()), indent);
                }
                if i == 0 {
                    p.gap();
                } else {
                    p.nl(indent);
                    p.text("| ");
                }
                p.text(k);
                if let Some(t) = v {
                    p.sep_child(" : ", t, Prec::Lowest, indent + 2);
                }
            }
            p.nl(indent);
            p.text(">");
        });
    }

    fn if_expr(&mut self, e: &Expr, parent: Prec, indent: usize) {
        let Expr::If {
            condition,
            then_branch,
            else_branch,
            ..
        } = e
        else {
            unreachable!()
        };
        self.line_or(e, parent, |p| {
            p.text("if ");
            p.node(condition, Prec::Lowest, indent + 3);
            p.nl(indent);
            p.flush(Pos::of(&then_branch.sloc()), indent);
            p.text("then ");
            p.node(then_branch, Prec::Lowest, indent + 5);
            p.nl(indent);
            p.flush(Pos::of(&else_branch.sloc()), indent);
            p.text("else ");
            p.node(else_branch, Prec::Lowest, indent + 5);
        });
    }

    fn arrow(&mut self, e: &Expr, parent: Prec, indent: usize) {
        let (head, binder, body) = match e {
            Expr::Lambda { binder, body, .. } => ("λ(", binder, body),
            Expr::Forall { binder, body, .. } => ("forall (", binder, body),
            _ => unreachable!(),
        };
        self.line_or(e, parent, |p| {
            p.text(head);
            p.binder(binder);
            p.sep_child(") -> ", body, Prec::Lowest, indent + 2);
        });
    }

    fn app_spine(&mut self, e: &Expr, parent: Prec, indent: usize) {
        let mut args: Vec<&Rc<Expr>> = Vec::new();
        let mut head = e;
        while let Expr::App { func, arg, .. } = head {
            args.push(arg);
            head = func;
        }
        args.reverse();
        self.line_or(e, parent, |p| {
            p.node(head, Prec::App, indent);
            // An argument that is itself an application must keep its
            // parens (`f (g x) y`, not `f g x y`): render at App.tighter()
            for arg in args {
                p.sep_child(" ", arg, Prec::App.tighter(), indent + 2);
            }
        });
    }

    /// `(e : T)`: one line when it fits, else the annotation drops below.
    fn annot(&mut self, e: &Expr, parent: Prec, indent: usize) {
        let Expr::Annot {
            expr,
            type_annotation,
            ..
        } = e
        else {
            unreachable!()
        };
        self.line_or(e, parent, |p| {
            // Annot is an atom: the parens are ours to print in broken mode
            p.text("(");
            p.node(expr, Prec::Lowest, indent + 1);
            p.sep_child(" : ", type_annotation, Prec::Lowest, indent + 1);
            p.text(")");
        });
    }

    /// Binary operators and everything else: one line when it fits, else the
    /// right operand drops to the next line after the operator.
    fn binary_or_line(&mut self, e: &Expr, parent: Prec, indent: usize) {
        let (left, op, right, prec) = match e {
            Expr::Combine { left, right, .. } => (left, "∧", right, Prec::Combine),
            Expr::Prefer { left, right, .. } => (left, "//", right, Prec::Prefer),
            Expr::And { left, right, .. } => (left, "&&", right, Prec::And),
            Expr::Or { left, right, .. } => (left, "||", right, Prec::Or),
            Expr::Equal { left, right, .. } => (left, "==", right, Prec::Equal),
            Expr::NotEqual { left, right, .. } => (left, "!=", right, Prec::NotEqual),
            Expr::Less { left, right, .. } => (left, "<", right, Prec::Compare),
            Expr::LessOrEqual { left, right, .. } => (left, "<=", right, Prec::Compare),
            Expr::Greater { left, right, .. } => (left, ">", right, Prec::Compare),
            Expr::GreaterOrEqual { left, right, .. } => (left, ">=", right, Prec::Compare),
            Expr::Add { left, right, .. } => (left, "+", right, Prec::Plus),
            Expr::Subtract { left, right, .. } => (left, "-", right, Prec::Plus),
            Expr::Multiply { left, right, .. } => (left, "*", right, Prec::Times),
            Expr::Divide { left, right, .. } => (left, "/", right, Prec::Times),
            Expr::Modulo { left, right, .. } => (left, "%", right, Prec::Times),
            Expr::ListAppend { list, element, .. } => (list, "#", element, Prec::ListAppend),
            Expr::TextConcat { left, right, .. } => (left, "++", right, Prec::TextAppend),
            Expr::CombineTypes { left, right, .. } => (left, "⩓", right, Prec::CombineTypes),
            Expr::TypeEquiv { left, right, .. } => (left, "≡", right, Prec::Equiv),
            Expr::ImportAlt { left, right, .. } => (left, "?", right, Prec::ImportAlt),
            _ => {
                self.text(&one_line(e, parent));
                return;
            }
        };
        self.line_or(e, parent, |p| {
            p.node(left, prec, indent);
            let op = alloc::format!(" {} ", op);
            p.sep_child(&op, right, prec.tighter(), indent + 2);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::Parser;

    fn fmt_str(s: &str) -> String {
        let ctx = crate::Context::new();
        format_source("<source>", s, &ctx).expect("format failed")
    }

    fn parse(s: &str) -> String {
        format!("{}", Parser::parse_source(s).expect("parse failed"))
    }

    #[test]
    fn roundtrip_and_idempotent() {
        for src in [
            "{ a = 1, b = [ 1, 2, 3 ] }",
            "let x = 1 in let y = 2 in x + y",
            "\\(x : Natural) -> x + 1",
            "if True then 1 else 2",
            "Some 1",
            "< A : Natural | B >.A 1",
            "merge { A = \\x : Natural -> x } (< A = 1 >)",
            "\"a ${\"x\"} b\"",
            "\"quote \\\" dollar \\$ backslash \\\\ newline \\n\"",
        ] {
            let once = fmt_str(src);
            let twice = fmt_str(&once);
            assert_eq!(once, twice, "not idempotent: {}", src);
            // the formatted output re-parses to the same AST
            assert_eq!(parse(src), parse(&once), "roundtrip broke: {}", src);
        }
    }

    #[test]
    fn breaks_long_records() {
        let src = "{ a = 1, bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb = 2 }";
        let out = fmt_str(src);
        assert!(
            out.contains("\n, bbbb"),
            "expected multi-line record:\n{}",
            out
        );
    }

    #[test]
    fn keeps_comments() {
        let out = fmt_str("-- header\nlet x = 1 -- trailing\nin  x + 1");
        assert_eq!(out, "-- header\nlet x = 1\n-- trailing\nin x + 1\n");
    }

    #[test]
    fn comments_stay_in_their_construct() {
        let src = "let\n  -- a\n  x = 1\nin\n  { y = x -- b\n  , z =\n    [ 1 -- c\n    , 2\n    ]\n  }\n";
        let out = fmt_str(src);
        let got: Vec<&str> = out
            .lines()
            .map(str::trim_start)
            .filter(|l| l.starts_with("--"))
            .collect();
        assert_eq!(got, ["-- a", "-- b", "-- c"], "in:\n{}", out);
        assert_eq!(out, fmt_str(&out), "not idempotent:\n{}", out);
    }

    #[test]
    fn parenthesizes_nested_app_args() {
        // `f (g x) y` must keep the parens: `f g x y` re-parses differently
        let src = "f (g xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx) yyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyy";
        let out = fmt_str(src);
        assert_eq!(parse(src), parse(&out));
        assert!(out.contains("(g "), "lost parens:\n{}", out);
    }
}
