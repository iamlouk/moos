-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorListConcatenateRhsEmptyA.dhall | FileCheck %s

-- CHECK: {{\\T : Type -> \\x : List T -> x}}
