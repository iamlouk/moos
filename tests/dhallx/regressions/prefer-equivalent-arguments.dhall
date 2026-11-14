-- Regression: `l ⫽ r` collapses to `l` when the operands are judgmentally
-- equal (beta-normalization's `l₀ ≡ r` rule). Without it `x ⫽ x` stayed stuck
-- as `x // x`, which the reference reduces to `x`.
--
-- The generated dhall-lang test for this (RightBiasedMergeEquivalentArguments)
-- used to pass anyway: its FileCheck pattern was unanchored, so `{{... -> x}}`
-- matched inside `... -> x // x`. The generator now passes
-- `--match-full-lines`, and this test pins the behaviour directly.
-- RUN: %dhall --normalize < %s | FileCheck --match-full-lines %s
-- CHECK: { a = \x : { a : Bool } -> x, b = \x : { a : Bool } -> x, c = \x : { a : Bool } -> x, d = \x : { a : Bool } -> x // { a = True } }
{ a = \(x : { a : Bool }) -> x ⫽ x
, b = \(x : { a : Bool }) -> x ⫽ x ⫽ x
, c = \(x : { a : Bool }) -> x ⫽ (x ⫽ x)
, d = \(x : { a : Bool }) -> x ⫽ { a = True }
}
