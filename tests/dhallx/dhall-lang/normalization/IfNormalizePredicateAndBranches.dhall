-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IfNormalizePredicateAndBranchesA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\b : Bool -> \\x : Natural -> \\y : Natural -> if b then x else y}}
