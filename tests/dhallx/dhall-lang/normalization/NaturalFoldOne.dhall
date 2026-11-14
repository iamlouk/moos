-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalFoldOneA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> True}}
