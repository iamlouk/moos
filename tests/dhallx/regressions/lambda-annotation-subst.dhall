-- Regression: `subst` must not shift the value in a binder's declared type.
--
-- A binder's declared type (and a `let`'s value) is in scope of the OUTER
-- binders, so only the body sits under the binder being rebuilt. Shifting the
-- value for the annotation too produced an out-of-scope de Bruijn index
-- (`\y : y@1 -> y`), and the same bug in a `let`'s value turned a well-typed
-- term into "unbound variable: y".
--
-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: { a = \y : Type -> \y : y -> y, b = \y : Type -> \y : y -> y }
{ a = \(y : Type) -> (\(x : Type) -> \(y : x) -> y) y
, b = \(y : Type) -> (\(x : Type) -> let y = x in \(y : x) -> y) y
}
