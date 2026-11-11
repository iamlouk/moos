-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorListConcatenateNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{\\T : Type -> \\x : List T -> \\y : List T -> x ⫽ y}}
