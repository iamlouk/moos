-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalFoldZeroA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> x}}
