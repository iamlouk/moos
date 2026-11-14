-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorListConcatenateNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\T : Type -> \\x : List T -> \\y : List T -> x ⫽ y}}
