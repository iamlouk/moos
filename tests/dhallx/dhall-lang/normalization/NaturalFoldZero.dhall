-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalFoldZeroA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> x}}
