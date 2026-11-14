-- RUN: %dhall --check %lang/tests/type-inference/success/unit/AssertAlphaA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\(\\x : Bool -> x\) ≡ \(\\y : Bool -> y\)}}
