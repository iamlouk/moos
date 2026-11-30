//! `dhall --format`: parse, then pretty-print in a canonical multi-line
//! layout. The AST does not carry comments, so the lexer captures them as
//! trivia (`lex::Comment`) and the printer re-emits each comment on its own
//! line just before the node that followed it in the source (anchored by
//! source line numbers; the traversal prints nodes in source order).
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
        comments,
        ci: 0,
    };
    p.node(expr, Prec::Lowest, 0);
    p.flush_before(usize::MAX, 0);
    while p.out.ends_with('\n') {
        p.out.pop();
    }
    p.out.push('\n');
    p.out
}

struct Printer<'a> {
    out: String,
    /// column of the next character (chars, not bytes)
    col: usize,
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
        self.out.push_str(s);
    }

    fn nl(&mut self, indent: usize) {
        self.out.push('\n');
        for _ in 0..indent {
            self.out.push(' ');
        }
        self.col = indent;
    }

    /// Does the one-line rendering `s` fit on the current line?
    fn fits(&self, s: &str) -> bool {
        !s.contains('\n') && self.col + s.len() <= WIDTH
    }

    /// Write `sep` + the child on this line when it fits, else break: newline
    /// at `indent` and print the child multi-line. Never leaves a trailing
    /// separator before the newline.
    fn sep_child(&mut self, sep: &str, child: &Expr, prec: Prec, indent: usize) {
        let one = to_prec_string(child, prec);
        if self.fits(&one) {
            self.text(sep);
            self.text(&one);
        } else {
            self.text(sep.trim_end());
            self.nl(indent);
            self.node(child, prec, indent);
        }
    }

    /// Emit every pending comment on or before `line`, each on its own line
    /// at `indent`, before the node at `line` is printed.
    fn flush_before(&mut self, line: usize, indent: usize) {
        while self.ci < self.comments.len() && self.comments[self.ci].line <= line {
            let text = self.comments[self.ci].text.clone();
            self.ci += 1;
            if self.col != indent {
                self.nl(indent);
            }
            self.text(&text);
            self.nl(indent);
        }
    }

    /// Print `e`; `parent` is the precedence of the surrounding context,
    /// `indent` the column at which continuation lines align. Parens required
    /// by `parent` wrap the whole (possibly multi-line) rendering.
    fn node(&mut self, e: &Expr, parent: Prec, indent: usize) {
        let sloc = e.sloc();
        if sloc.line > 0 {
            self.flush_before(sloc.line as usize, indent);
        }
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
                self.line_or(e, parent, indent, |p| {
                    p.text("Some");
                    p.sep_child(" ", value, Prec::Completion, indent + 2);
                });
            }
            Expr::OptionalNone { elem_type, .. } => {
                self.line_or(e, parent, indent, |p| {
                    p.text("None");
                    p.sep_child(" ", elem_type, Prec::Completion, indent + 2);
                });
            }
            _ => self.binary_or_line(e, parent, indent),
        }
    }

    /// One-line rendering (with precedence parens) when it fits, else fall
    /// through to `broken` for a multi-line layout.
    fn line_or(&mut self, e: &Expr, parent: Prec, indent: usize, broken: impl FnOnce(&mut Self)) {
        // Even on the one-line path, pending comments must not fall through
        // to EOF: emit the ones on or before this node's line first
        let sloc = e.sloc();
        if sloc.line > 0 {
            self.flush_before(sloc.line as usize, indent);
        }
        let one = to_prec_string(e, parent);
        if self.fits(&one) {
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
        self.line_or(e, Prec::Lowest, indent, |p| {
            for (binder, value) in &lets {
                p.text("let ");
                p.binder(binder);
                p.sep_child(" = ", value, Prec::Lowest, indent + 6);
                p.nl(indent);
            }
            p.sep_child("in ", body, Prec::Lowest, indent + 3);
        });
    }

    fn binder(&mut self, binder: &VarDef) {
        self.text(&binder.name);
        if let Some(t) = &binder.declared_type {
            self.text(" : ");
            self.text(&to_prec_string(t, Prec::Lowest));
        }
    }

    fn record(&mut self, e: &Expr, parent: Prec, indent: usize) {
        let fields: &[(Rc<str>, Rc<Expr>)] = match e {
            Expr::Record { fields, .. } | Expr::RecordType { fields, .. } => fields,
            _ => unreachable!(),
        };
        self.line_or(e, parent, indent, |p| {
            let is_type = matches!(e, Expr::RecordType { .. });
            let sep = if is_type { " : " } else { " = " };
            p.text("{ ");
            for (i, (k, v)) in fields.iter().enumerate() {
                if i > 0 {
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
        self.line_or(e, parent, indent, |p| {
            p.text("[");
            for (i, elem) in elems.iter().enumerate() {
                if i == 0 {
                    p.text(" ");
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
        self.line_or(e, parent, indent, |p| {
            p.text("< ");
            for (i, (k, v)) in alts.iter().enumerate() {
                if i > 0 {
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
        self.line_or(e, parent, indent, |p| {
            p.text("if ");
            p.node(condition, Prec::Lowest, indent + 3);
            p.nl(indent);
            p.text("then ");
            p.node(then_branch, Prec::Lowest, indent + 5);
            p.nl(indent);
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
        self.line_or(e, parent, indent, |p| {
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
        self.line_or(e, parent, indent, |p| {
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
        self.line_or(e, parent, indent, |p| {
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
                self.text(&to_prec_string(e, parent));
                return;
            }
        };
        self.line_or(e, parent, indent, |p| {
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
        assert_eq!(out, "-- header\n-- trailing\nlet x = 1 in x + 1\n");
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
