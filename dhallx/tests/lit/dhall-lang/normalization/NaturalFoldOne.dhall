-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalFoldOneA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> True}}
