-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IfNormalizePredicateAndBranchesA.dhall | FileCheck %s

-- CHECK: {{\\b : Bool -> \\x : Natural -> \\y : Natural -> if b then x else y}}
