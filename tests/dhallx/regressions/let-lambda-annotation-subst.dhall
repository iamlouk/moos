-- Regression: a let-bound type used as a lambda annotation must be
-- substituted before the binder's type is cached (Var.def relink after subst)
-- RUN: %dhall --check < %s | FileCheck %s
-- CHECK: forall (x : { a : Text }) -> Text
let S = { a : Text } in λ(x : S) → x.a
