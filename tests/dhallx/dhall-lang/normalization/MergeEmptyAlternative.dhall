-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/MergeEmptyAlternativeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> x}}
